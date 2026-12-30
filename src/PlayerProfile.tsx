import { useCallback, useEffect, useRef, useState } from "react";
import { message, request, type PlayerSession } from "./bridge";

// Twitch authenticates its iframe with its own site session. A WebView profile
// check is a hint only. The SDK never confirms account identity or ad benefits.
export function usePlayerProfile(
  login: string | undefined,
  reload: () => void,
) {
  const [profile, show] = useState<PlayerSession>();
  const [issue, report] = useState("");
  const [later, defer] = useState(false);
  const [opening, busy] = useState(false);
  // Only a new device approval may launch Twitch. Restoring a saved
  // connection, returning focus and polling must never reopen a closed window.
  const afterApproval = useRef(false);
  const previous = useRef<PlayerSession | undefined>(undefined);
  const pending = useRef<AbortController | undefined>(undefined);
  const refresh = useCallback(
    async (signIn = false) => {
      if (pending.current) {
        if (!signIn) return;
        // A focus refresh must not swallow a click on the sign-in button.
        pending.current.abort();
      }
      const task = new AbortController();
      pending.current = task;
      if (signIn) busy(true);
      try {
        let next = await request(
          signIn ? "playerSignIn" : "playerSession",
          undefined,
          task.signal,
        );
        if (task.signal.aborted) return;
        if (afterApproval.current) {
          afterApproval.current = false;
          if (!next.active && !next.open && !signIn) {
            busy(true);
            next = await request("playerSignIn", undefined, task.signal);
            if (task.signal.aborted) return;
          }
        }
        const last = previous.current;
        if (
          last &&
          (last.active !== next.active || last.login !== next.login)
        ) {
          reload();
          defer(false);
        }
        previous.current = next;
        show(next);
        report("");
      } catch (e) {
        if (!task.signal.aborted) {
          afterApproval.current = false;
          report(message(e));
        }
      } finally {
        if (pending.current === task) {
          pending.current = undefined;
          busy(false);
        }
      }
    },
    [reload],
  );

  useEffect(() => {
    previous.current = undefined;
    show(undefined);
    report("");
    busy(false);
    defer(false);
    if (!login) return;
    const inspect = () => void refresh();
    inspect();
    window.addEventListener("focus", inspect);
    return () => {
      afterApproval.current = false;
      pending.current?.abort();
      pending.current = undefined;
      window.removeEventListener("focus", inspect);
    };
  }, [login, refresh]);

  useEffect(() => {
    if (!profile?.open) return;
    const timer = window.setInterval(() => void refresh(), 2000);
    return () => window.clearInterval(timer);
  }, [profile?.open, refresh]);

  const mismatch =
    profile?.login && profile.login.toLowerCase() !== login?.toLowerCase();
  const action = (
    <button disabled={opening} onClick={() => void refresh(true)}>
      {opening
        ? "Opening Twitch…"
        : profile?.open
          ? "Return to Twitch"
          : profile?.active
            ? "Manage player account"
            : "Sign in to player"}
    </button>
  );
  const status =
    issue ||
    (profile?.open
      ? "Finish on Twitch, then close the sign-in window."
      : mismatch
        ? `The player profile shows ${profile.login}. You connected ${login}.`
        : profile?.active
          ? `Twitch session detected${profile.login ? " for " + profile.login : ""}.`
          : profile
            ? "Sign in to the player for Turbo and eligible subscriber benefits."
            : "Checking the player profile…");

  return {
    afterApproval,
    waiting: !issue && (!profile || profile.open),
    prompt:
      login &&
      !later &&
      (issue || (profile && (!profile.active || mismatch || profile.open))) ? (
        <div className="notice" role="status">
          {status}
          {action}
          <button onClick={() => defer(true)}>Dismiss</button>
        </div>
      ) : null,
    section: login && (
      <div>
        <h3>Twitch player</h3>
        <p role="status">{status}</p>
        {action}
        <p>
          Your browser and this player have separate Twitch sessions. If ads
          continue, use Open on Twitch in your signed-in browser.
        </p>
      </div>
    ),
  };
}
