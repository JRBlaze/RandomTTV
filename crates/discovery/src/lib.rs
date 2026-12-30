//! A short-lived, category-balanced timeline built from Helix Get Streams pages.
//! Cursors are opaque and belong to one category. Never infer offsets from counts.

use futures::future::try_join_all;
use rand::seq::{IndexedMutRandom, IndexedRandom};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::time::{Duration, Instant};

const TTL: Duration = Duration::from_secs(90);
const HISTORY: usize = 100;
const MAX_CATEGORIES: usize = 24;
const SEARCHING: &str = "Still searching for smaller streams. Try again to continue the search.";
const EMPTY: &str = "No matching streams are live. Try another language, viewer limit or category.";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct Stream {
    pub user_login: String,
    pub user_name: String,
    pub game_id: String,
    pub game_name: String,
    pub title: String,
    pub viewer_count: u32,
    #[serde(default)]
    pub language: String,
}

impl Stream {
    fn matches_language(&self, language: &str) -> bool {
        language.is_empty() || self.language == language
    }
}

#[derive(Deserialize, Default)]
pub struct Page {
    pub data: Vec<Stream>,
    #[serde(default)]
    pub pagination: Pagination,
}

#[derive(Deserialize, Default)]
pub struct Pagination {
    pub cursor: Option<String>,
}

#[derive(Deserialize, Copy, Clone)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Shuffle,
    Up,
    Down,
}

#[derive(Default)]
struct Pool {
    id: String,
    next: Option<String>,
    finished: bool,
    streams: Vec<Stream>,
    drawn: HashSet<String>,
}

impl Pool {
    fn needs_more(&self) -> bool {
        !self.finished && self.streams.len() == self.drawn.len()
    }

    async fn scan<F, Fut>(
        &mut self,
        pages: usize,
        cap: u32,
        language: &str,
        fetch: &F,
    ) -> Result<(), String>
    where
        F: Fn(String, Option<String>) -> Fut,
        Fut: Future<Output = Result<Page, String>>,
    {
        for _ in 0..pages {
            if !self.needs_more() {
                break;
            }
            let page = fetch(self.id.clone(), self.next.clone()).await?;
            let cursor = page.pagination.cursor.filter(|s| !s.is_empty());
            self.finished = cursor.is_none() || cursor == self.next;
            self.next = cursor;
            for stream in page.data {
                // Helix can repeat logins between pages as viewer counts change.
                if stream.game_id == self.id
                    && stream.matches_language(language)
                    && stream.viewer_count <= cap
                    && !stream.user_login.is_empty()
                    && stream.user_login.len() <= 25
                    && stream
                        .user_login
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    && !self
                        .streams
                        .iter()
                        .any(|s| s.user_login == stream.user_login)
                {
                    self.streams.push(stream);
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Deck {
    language: String,
    created: Option<Instant>,
    cap: u32,
    pools: Vec<Pool>,
    history: VecDeque<Stream>,
    index: usize,
}

impl Deck {
    /// Language is part of the Helix cursor, pool and history identity.
    pub fn set_language(&mut self, language: &str) {
        if self.language != language {
            *self = Self {
                language: language.into(),
                ..Self::default()
            };
        }
    }

    /// Up goes back and Down goes forward through a randomized timeline. Either
    /// end can grow. Shuffle always takes a fresh draw, discarding forward history.
    /// Supply a fetcher requesting first=100 for the given game ID and cursor.
    pub async fn pick<F, Fut>(
        &mut self,
        ids: &[String],
        cap: u32,
        direction: Direction,
        fetch: F,
    ) -> Result<Stream, String>
    where
        F: Fn(String, Option<String>) -> Fut,
        Fut: Future<Output = Result<Page, String>>,
    {
        if ids.is_empty() || ids.len() > MAX_CATEGORIES || ids.iter().any(|s| s.trim().is_empty()) {
            return Err("Select between 1 and 24 categories.".into());
        }
        let mut keys = ids.to_vec();
        keys.sort_unstable();
        keys.dedup();
        if self.cap != cap
            || self.created.is_none_or(|t| t.elapsed() >= TTL)
            || self.pools.iter().map(|p| &p.id).ne(keys.iter())
        {
            *self = Self {
                created: Some(Instant::now()),
                language: std::mem::take(&mut self.language),
                cap,
                pools: keys
                    .into_iter()
                    .map(|id| Pool {
                        id,
                        ..Pool::default()
                    })
                    .collect(),
                ..Self::default()
            };
        }

        match direction {
            Direction::Up if self.index > 0 => self.index -= 1,
            Direction::Down if self.index + 1 < self.history.len() => self.index += 1,
            _ => {
                // Bound fan-out and total work. Keep successful pages if another
                // request fails, or the user cancels and retries a deep search.
                let pending = self.pools.iter().filter(|p| p.needs_more()).count();
                let budget = (24 / pending.max(1)).min(8);
                for batch in self.pools.chunks_mut(4) {
                    try_join_all(
                        batch
                            .iter_mut()
                            .map(|p| p.scan(budget, cap, &self.language, &fetch)),
                    )
                    .await?;
                }
                let stream = self.draw()?;
                if matches!(direction, Direction::Up) {
                    self.history.push_front(stream);
                    self.history.truncate(HISTORY);
                } else {
                    self.history.truncate(self.index + 1);
                    self.history.push_back(stream);
                    if self.history.len() > HISTORY {
                        self.history.pop_front();
                    }
                    self.index = self.history.len() - 1;
                }
            }
        }
        Ok(self.history[self.index].clone())
    }

    fn draw(&mut self) -> Result<Stream, String> {
        let last = self.history.get(self.index);
        let different = |s: &Stream| last.is_none_or(|prev| prev.user_login != s.user_login);
        let mut eligible: Vec<_> = self
            .pools
            .iter_mut()
            .filter(|p| p.streams.iter().any(different))
            .collect();
        if eligible.is_empty() {
            if self.pools.iter().any(|p| !p.finished) {
                return Err(SEARCHING.into());
            }
            self.created = None; // A manual retry should refresh a spent search.
            return Err(if last.is_some() {
                "Only one matching stream is live. Raise the viewer limit or add a category."
            } else {
                EMPTY
            }
            .into());
        }
        // Give each eligible category equal weight regardless of its audience
        // or number of channels. Exclude the previous category when possible.
        if eligible.len() > 1 {
            eligible.retain(|p| last.is_none_or(|prev| prev.game_id != p.id));
        }
        let mut rng = rand::rng();
        let pool = eligible.choose_mut(&mut rng).unwrap();
        let mut choices: Vec<_> = pool.streams.iter().filter(|s| different(s)).collect();
        if choices.iter().all(|s| pool.drawn.contains(&s.user_login)) {
            pool.drawn.clear();
        }
        choices.retain(|s| !pool.drawn.contains(&s.user_login));
        let stream = *choices.choose(&mut rng).unwrap();
        pool.drawn.insert(stream.user_login.clone());
        Ok(stream.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::Direction::*;
    use super::*;
    use futures::executor::block_on;
    use std::cell::Cell;
    use std::future::{ready, Ready};

    fn row(id: &str, login: &str, count: u32) -> Stream {
        Stream {
            user_login: login.into(),
            user_name: login.into(),
            game_id: id.into(),
            game_name: id.into(),
            title: format!("{login} live"),
            viewer_count: count,
            language: "en".into(),
        }
    }

    fn page(data: Vec<Stream>, cursor: Option<&str>) -> Page {
        Page {
            data,
            pagination: Pagination {
                cursor: cursor.map(String::from),
            },
        }
    }

    fn sample(id: String, after: Option<String>) -> Ready<Result<Page, String>> {
        if id == "offline" {
            return ready(Err("offline".into()));
        }
        assert!(after.is_none());
        let rows = (0..3)
            .map(|i| row(&id, &format!("test_{id}_{i}"), i))
            .collect();
        ready(Ok(page(rows, None)))
    }

    fn play(deck: &mut Deck, direction: Direction) -> Stream {
        block_on(deck.pick(&["1".into(), "2".into(), "3".into()], 2, direction, sample)).unwrap()
    }

    #[test]
    fn language_changes_discard_cached_streams_and_history_in_both_directions() {
        let mut deck = Deck::default();
        let ids = ["1".to_string()];
        let fetch = |_: String, _: Option<String>| {
            let mut fr = row("1", "fr_channel", 2);
            fr.language = "fr".into();
            ready(Ok(page(
                vec![row("1", "one", 1), row("1", "two", 1), fr],
                None,
            )))
        };
        deck.set_language("en");
        let first = block_on(deck.pick(&ids, 2, Shuffle, fetch)).unwrap();
        assert_eq!(first.language, "en");
        deck.set_language("en");
        assert_ne!(first, block_on(deck.pick(&ids, 2, Down, fetch)).unwrap());
        deck.set_language("fr");
        assert_eq!(
            block_on(deck.pick(&ids, 2, Up, fetch)).unwrap().language,
            "fr"
        );
        assert_eq!(deck.history.len(), 1);
        deck.set_language("");
        assert_eq!(
            block_on(deck.pick(&ids, 1, Down, fetch)).unwrap().language,
            "en"
        );
        deck.set_language("de");
        assert_eq!(
            block_on(deck.pick(&ids, 2, Shuffle, fetch)).unwrap_err(),
            EMPTY
        );
    }

    #[test]
    fn wire_format_and_sendable_api() {
        let raw = r#"{"data":[{"user_login":"a","user_name":"A","game_id":"5","game_name":"Art","title":"Painting","viewer_count":4,"extra":true}],"pagination":{}}"#;
        let parsed: Page = serde_json::from_str(raw).unwrap();
        assert!(parsed.data[0].matches_language(""));
        assert!(!parsed.data[0].matches_language("en"));
        assert!(!parsed.data[0].matches_language("other"));
        let mut other = row("5", "another", 1);
        other.language = "other".into();
        assert!(other.matches_language("other"));
        assert_eq!(
            serde_json::to_value(&parsed.data[0]).unwrap()["title"],
            "Painting"
        );
        assert_eq!(parsed.pagination.cursor, None);
        assert!(matches!(
            serde_json::from_str::<Direction>(r#""up""#).unwrap(),
            Up
        ));
        fn is_send<T: Send>(_: T) {}
        is_send(Deck::default().pick(&[], 1, Shuffle, sample));
    }

    #[test]
    fn rotation_works_in_both_directions_and_shuffle_branches() {
        let mut deck = Deck::default();
        let a = play(&mut deck, Up);
        let b = play(&mut deck, Up);
        assert_ne!(a.game_id, b.game_id);
        assert_eq!(a, play(&mut deck, Down));
        let c = play(&mut deck, Down);
        assert_ne!(a.game_id, c.game_id);
        assert_eq!(a, play(&mut deck, Up));
        let d = play(&mut deck, Shuffle);
        assert_ne!(a.game_id, d.game_id);
        assert_eq!(deck.index, 2);
        assert_eq!(deck.history.len(), 3);
        for direction in [Down, Shuffle, Up] {
            let mut prev = deck.history[deck.index].clone();
            for _ in 0..150 {
                let chosen = play(&mut deck, direction);
                assert_ne!(chosen.game_id, prev.game_id);
                assert_ne!(chosen.user_login, prev.user_login);
                assert!(deck.history.len() <= HISTORY);
                prev = chosen;
            }
        }
    }

    #[test]
    fn draws_without_replacement_and_excludes_off_filter_results() {
        let mut deck = Deck::default();
        let calls = Cell::new(0);
        let mut names = HashSet::new();
        for _ in 0..3 {
            let stream = block_on(deck.pick(&["5".into(), "5".into()], 1, Shuffle, |_, _| {
                calls.set(calls.get() + 1);
                ready(Ok(page(
                    vec![
                        row("5", "zero", 0),
                        row("5", "one", 1),
                        row("5", "ok_2", 1),
                        row("5", "over", 2),
                        row("3", "other", 0),
                        row("5", "", 0),
                        row("5", "no/urls", 0),
                        row("5", &"a".repeat(26), 0),
                        row("5", "one", 0),
                    ],
                    None,
                )))
            }))
            .unwrap();
            names.insert(stream.user_login);
        }
        assert_eq!(
            names,
            HashSet::from(["zero".into(), "one".into(), "ok_2".into()])
        );
        assert_eq!(calls.get(), 1);
        assert_eq!(deck.pools[0].streams.len(), 3);
    }

    #[test]
    fn validates_input_and_refreshes_on_change_or_expiry() {
        let mut deck = Deck::default();
        for ids in [vec![], vec![" ".into()], vec!["1".into(); 25]] {
            assert!(block_on(deck.pick(&ids, 2, Down, sample)).is_err());
        }
        let error = block_on(deck.pick(&["offline".into()], 2, Down, sample)).unwrap_err();
        assert_eq!(error, "offline");
        let a = play(&mut deck, Up);
        let ids = ["3".into(), "1".into(), "2".into()];
        let b = block_on(deck.pick(&ids, 2, Down, sample)).unwrap();
        assert_ne!(a.game_id, b.game_id);
        assert_eq!(deck.history.len(), 2);
        let c = block_on(deck.pick(&ids, 0, Up, sample)).unwrap();
        assert_eq!(c.viewer_count, 0);
        assert_eq!(deck.history.len(), 1);
        let d = block_on(deck.pick(&["4".into()], 0, Shuffle, sample)).unwrap();
        assert_eq!(d.game_id, "4");
        let only = block_on(deck.pick(&["4".into()], 0, Down, sample)).unwrap_err();
        assert!(only.starts_with("Only one"));
        play(&mut deck, Down);
        play(&mut deck, Shuffle);
        deck.created = Some(Instant::now() - TTL);
        play(&mut deck, Up);
        assert_eq!(deck.history.len(), 1);
    }

    #[test]
    fn deep_search_resumes_across_failures_and_obeys_page_budget() {
        let mut deck = Deck::default();
        let ids = ["a".into()];
        let calls = Cell::new(0);
        let interrupted = Cell::new(false);
        let fetch = |id: String, after: Option<String>| {
            let n = calls.get();
            assert_eq!(after, (n > 0).then(|| format!("opaque{n}")));
            if n == 8 && !interrupted.replace(true) {
                return ready(Err("offline".into()));
            }
            calls.set(n + 1);
            let rows = vec![row(&id, "stream", if n == 8 { 0 } else { 1 })];
            ready(Ok(page(rows, Some(&format!("opaque{}", n + 1)))))
        };
        assert_eq!(
            block_on(deck.pick(&ids, 0, Up, fetch)).unwrap_err(),
            SEARCHING
        );
        assert_eq!(calls.get(), 8);
        let err = block_on(deck.pick(&ids, 0, Shuffle, fetch)).unwrap_err();
        assert_eq!(err, "offline");
        assert_eq!(
            block_on(deck.pick(&ids, 0, Down, fetch))
                .unwrap()
                .viewer_count,
            0
        );
        assert_eq!(calls.get(), 9);
    }

    #[test]
    fn asynchronous_requests_are_batched_and_can_be_cancelled() {
        use std::task::Poll;
        let ids: Vec<_> = (1..=24).map(|n| n.to_string()).collect();
        let active = &Cell::new(0);
        let peak = &Cell::new(0);
        let fetch = |id: String, _: Option<String>| async move {
            let channel = row(&id, &id, 1);
            active.set(active.get() + 1);
            peak.set(peak.get().max(active.get()));
            let mut waiting = true;
            futures::future::poll_fn(|cx| {
                if std::mem::take(&mut waiting) {
                    cx.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
            active.set(active.get() - 1);
            Ok(page(vec![channel], None))
        };
        let mut deck = Deck::default();
        use futures::FutureExt;
        let cancelled = deck.pick(&ids, 1, Down, fetch).now_or_never();
        assert!(cancelled.is_none());
        assert!(deck.history.is_empty());
        active.set(0);
        let chosen = block_on(deck.pick(&ids, 1, Down, fetch)).unwrap();
        assert!(ids.contains(&chosen.game_id));
        assert_eq!(peak.get(), 4);
        assert_eq!(active.get(), 0);
    }

    #[test]
    fn empty_and_repeated_cursors_stop_and_allow_refresh() {
        let mut deck = Deck::default();
        let ids = ["1".into()];
        for cursor in ["same", ""] {
            let error =
                block_on(deck.pick(&ids, 5, Up, |_, _| ready(Ok(page(vec![], Some(cursor))))))
                    .unwrap_err();
            assert_eq!(error, EMPTY);
        }
        assert!(block_on(deck.pick(&ids, 5, Shuffle, sample)).is_ok());
    }
}
