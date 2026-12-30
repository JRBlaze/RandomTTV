import { useEffect, useRef, useState } from "react";
import {
  Check,
  Languages,
  ImageOff,
  Plus,
  Search,
  SlidersHorizontal,
  Undo2,
  Users,
  X,
} from "lucide-react";
import { type Category, type Preferences, request, message } from "./bridge";

// Twitch labels broadcasts with ISO 639-1 codes or the separate "other" value.
const names = new Intl.DisplayNames(["en"], { type: "language" });
const languages =
  "ar az be bg bn ca cs da de el en es et eu fa fi fr gl he hi hr hu id it ja ka kk ko lt lv mk ms nl no pa pl pt ro ru sk sl sq sr sv ta te th tl tr uk ur vi zh"
    .split(" ")
    .map((code) => ({ code, name: names.of(code)! }))
    .sort((a, b) => a.name.localeCompare(b.name, "en"));

function Art({ id }: { id: string }) {
  const [broken, fail] = useState(false);
  return broken ? (
    <span className="broken">
      <ImageOff />
    </span>
  ) : (
    <img
      alt=""
      onError={() => fail(true)}
      src={"https://static-cdn.jtvnw.net/ttv-boxart/" + id + "-78x108.jpg"}
    />
  );
}

interface Props {
  prefs: Preferences;
  connected: boolean;
  connect: () => void;
  change: (patch: Partial<Preferences>) => void;
  invalid: (value: boolean) => void;
}

export function Filters({ prefs, connected, connect, change, invalid }: Props) {
  const [query, search] = useState("");
  const [matches, results] = useState<Category[]>([]);
  const [status, info] = useState<{ text: string; retry?: boolean }>();
  const [again, retry] = useState(0);
  const [removed, undo] = useState<{ category: Category; index: number }>();
  const [limit, display] = useState(String(prefs.maximum));
  const field = useRef<HTMLInputElement>(null);
  const { categories } = prefs;
  const count = categories.filter((c) => c.enabled).length;
  const searching = Boolean(query.trim());
  const full = categories.length >= 24;
  const valid = /^\d{1,8}$/.test(limit) && Number(limit) <= 10_000_000;
  useEffect(() => {
    if (!connected || !searching) return;
    const controller = new AbortController();
    results([]);
    info({ text: "Searching Twitch…" });
    const timer = setTimeout(() => {
      request("search", { query: query.trim() }, controller.signal)
        .then((found) => {
          if (controller.signal.aborted) return;
          results(found);
          info(
            found.length
              ? undefined
              : { text: "No categories found. Try another name.", retry: true },
          );
        })
        .catch((err) => {
          if (!controller.signal.aborted)
            info({ text: message(err), retry: true });
        });
    }, 300);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  }, [connected, searching, query, again]);

  function choose(maximum: number) {
    display(String(maximum));
    invalid(false);
    change({ maximum });
  }
  function clear() {
    search("");
    field.current!.focus();
  }
  function toggle(item: Category) {
    change({
      categories: categories.map((c) =>
        c.id === item.id ? { ...c, enabled: !c.enabled } : c,
      ),
    });
  }
  return (
    <aside aria-label="Stream filters">
      <h2>
        <SlidersHorizontal />
        Stream filters
      </h2>
      <div className="limit">
        <div className="row">
          <label htmlFor="maximum">
            <Users />
            Max viewers
          </label>
          <input
            id="maximum"
            inputMode="numeric"
            type="text"
            maxLength={8}
            value={limit}
            aria-invalid={!valid}
            aria-describedby={valid ? undefined : "numberError"}
            onChange={(e) => {
              const raw = e.currentTarget.value;
              if (/^\d{1,8}$/.test(raw) && Number(raw) <= 10_000_000)
                choose(Number(raw));
              else {
                display(raw);
                invalid(true);
              }
            }}
          />
        </div>
        {!valid && (
          <p role="alert" id="numberError">
            Enter a whole number from 0 to 10,000,000.
          </p>
        )}
        <div className="presets">
          {[10, 25, 50, 100, 500].map((n) => (
            <button
              key={n}
              aria-pressed={valid && prefs.maximum === n}
              onClick={() => choose(n)}
            >
              {n}
            </button>
          ))}
        </div>
      </div>
      <div className="language">
        <label htmlFor="language">
          <Languages />
          Stream language
        </label>
        <select
          id="language"
          value={prefs.language}
          onChange={(event) => change({ language: event.currentTarget.value })}
        >
          <option value="">Any language</option>
          {languages.map(({ code, name }) => (
            <option key={code} value={code}>
              {name}
            </option>
          ))}
          <option value="other">Other</option>
        </select>
      </div>
      <div className="row cat-head">
        <h3>
          Categories <span className="count">{count} selected</span>
        </h3>
        {!!categories.length && (
          <button
            className="link"
            onClick={() =>
              change({
                categories: categories.map((c) => ({
                  ...c,
                  enabled: count !== categories.length,
                })),
              })
            }
          >
            {count === categories.length ? "Clear all" : "Select all"}
          </button>
        )}
      </div>
      <div className="search">
        <Search />
        <input
          ref={field}
          placeholder="Find a category"
          aria-label="Find a category"
          value={query}
          maxLength={100}
          onChange={(e) => search(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.stopPropagation();
              clear();
            }
          }}
        />
        {!!query && (
          <button
            title="Clear search"
            aria-label="Clear search"
            onClick={clear}
          >
            <X />
          </button>
        )}
      </div>
      <div className="category-scroll">
        {searching ? (
          <>
            {!connected ? (
              <button className="link" onClick={connect}>
                Connect Twitch to search
              </button>
            ) : (
              <>
                {status && (
                  <p role="status">
                    {status.text}{" "}
                    {status.retry && (
                      <button className="link" onClick={() => retry(again + 1)}>
                        Retry search
                      </button>
                    )}
                  </p>
                )}
                {full && (
                  <p role="status">
                    Remove a category to add another. You can keep up to 24.
                  </p>
                )}
                {matches.map((c) => {
                  const saved = categories.some((item) => item.id === c.id);
                  return (
                    <button
                      key={c.id}
                      className="category result"
                      disabled={saved || full}
                      aria-label={(saved ? "Added " : "Add ") + c.name}
                      onClick={() => {
                        change({
                          categories: [...categories, { ...c, enabled: true }],
                        });
                        clear();
                      }}
                    >
                      <Art id={c.id} />
                      <span>{c.name}</span>
                      {saved ? <Check /> : <Plus />}
                    </button>
                  );
                })}
              </>
            )}
          </>
        ) : (
          <>
            {!count && (
              <p role="status">
                {categories.length
                  ? "Select a category to shuffle."
                  : "Search for a category to start."}
              </p>
            )}
            {categories.map((c, index) => (
              <div key={c.id} className="category">
                <label>
                  <input
                    type="checkbox"
                    checked={c.enabled}
                    onChange={() => toggle(c)}
                  />
                  <Art id={c.id} />
                  <span>{c.name}</span>
                </label>
                <button
                  className="icon remove"
                  title={"Remove " + c.name}
                  aria-label={"Remove " + c.name}
                  onClick={() => {
                    undo({ category: c, index });
                    change({
                      categories: categories.filter((item) => item.id !== c.id),
                    });
                  }}
                >
                  <X />
                </button>
              </div>
            ))}
          </>
        )}
      </div>
      {removed &&
        !full &&
        !categories.some((c) => c.id === removed.category.id) && (
          <button
            className="link undo"
            onClick={() => {
              const list = categories.slice();
              list.splice(removed.index, 0, removed.category);
              change({ categories: list });
              undo(undefined);
            }}
          >
            <Undo2 />
            Undo removal of {removed.category.name}
          </button>
        )}
    </aside>
  );
}
