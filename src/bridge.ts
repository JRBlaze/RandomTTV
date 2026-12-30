export interface Category {
  id: string;
  name: string;
  enabled: boolean;
}
export interface Sound {
  volume: number;
  muted: boolean;
}
export interface Preferences extends Sound {
  categories: Category[];
  maximum: number;
  language: string;
  theme: "system" | "dark" | "light";
}
export interface Stream {
  user_login: string;
  user_name: string;
  game_name: string;
  viewer_count: number;
  title: string;
}
export interface Account {
  login: string;
  persistent: boolean;
}
export interface PlayerSession {
  active: boolean;
  login: string | null;
  open: boolean;
}
export interface Device {
  userCode: string;
  interval: number;
}
export type Direction = "shuffle" | "up" | "down";

declare global {
  interface Window {
    desktop: {
      platform: string;
      player: string;
      token: string;
      version: string;
    };
  }
}
interface Commands {
  load: [void, Preferences];
  save: [{ settings: Preferences }, null];
  restore: [void, Account | null];
  account: [void, Account | null];
  playerSession: [void, PlayerSession];
  playerSignIn: [void, PlayerSession];
  disconnect: [void, null];
  begin: [void, Device];
  activate: [{ code: string }, null];
  poll: [void, Account | null];
  search: [{ query: string }, Category[]];
  pick: [
    { ids: string[]; maximum: number; language: string; direction: Direction },
    Stream,
  ];
  open: [{ login: string }, null];
  check: [void, string | null];
  install: [{ version: string }, null];
}

export async function request<K extends keyof Commands>(
  action: K,
  input: Commands[K][0],
  signal?: AbortSignal,
): Promise<Commands[K][1]> {
  const response = await fetch("/api", {
    method: "POST",
    headers: {
      Authorization: "Bearer " + window.desktop.token,
      "Content-Type": "application/json",
    },
    body: JSON.stringify({ action, ...input }),
    signal,
    keepalive: action === "save",
  });
  const data = await response.json();
  if (!response.ok) throw data;
  return data;
}

export function message(reason: unknown) {
  return typeof reason === "string"
    ? reason
    : "Could not reach RandomTTV. Try again or restart the app.";
}

export function platform() {
  const mac = window.desktop.platform === "macos";
  return {
    mac,
    modifier: mac ? "⌘" : "Ctrl+",
    settings: mac ? "⌘," : "Ctrl+,",
  };
}
