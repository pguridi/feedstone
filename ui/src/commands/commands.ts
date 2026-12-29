import type { LucideIcon } from "lucide-react";
import {
  ArrowDownIcon, ArrowLeftIcon, ArrowUpIcon, BookmarkIcon, CheckCheckIcon, CheckIcon, CompassIcon, DownloadIcon, ExternalLinkIcon,
  HouseIcon, ListPlusIcon, PlayIcon, RefreshCwIcon, RotateCcwIcon, RotateCwIcon, RssIcon, SearchIcon, SettingsIcon, TagsIcon, TextIcon, Undo2Icon,
} from "lucide-react";
import type { Shortcut } from "../keyboard/shortcuts";
import type en from "../locales/en.json";

export type CommandId = keyof typeof en.commands.names;

export type Command = {
  id: CommandId;
  icon: LucideIcon;
  /** The first one is shown. */
  keys: Shortcut[];
  /** Whether holding the key down runs it again. */
  repeats?: boolean;
  /** Whether it acts on the current article. Nobody expects that while a folder or feed has the focus. */
  onArticle?: boolean;
  enabled: boolean;
  /** For commands that switch something on and off. */
  pressed?: boolean;
  run: () => void;
};

export type Commands = Record<CommandId, Command>;

type Fixed = Pick<Command, "icon" | "keys" | "repeats" | "onArticle">;

/** Also for the buttons in the reader. */
export const CHANGE_KEYS = { next: "n", previous: "shift+n" } as const satisfies Record<string, Shortcut>;

/** Every action, in the order of the menu. A new one needs a name in `commands.names`. */
const fixed: Record<CommandId, Fixed> = {
  next: { icon: ArrowDownIcon, keys: ["j"], repeats: true },
  previous: { icon: ArrowUpIcon, keys: ["k"], repeats: true },
  open: { icon: TextIcon, keys: ["enter"] },
  back: { icon: ArrowLeftIcon, keys: ["escape"] },
  done: { icon: CheckIcon, keys: ["e"], onArticle: true },
  done_all: { icon: CheckCheckIcon, keys: [] },
  undo: { icon: Undo2Icon, keys: ["z", "mod+z"] },
  save: { icon: BookmarkIcon, keys: ["s"], onArticle: true },
  original: { icon: ExternalLinkIcon, keys: ["o"], onArticle: true },
  next_change: { icon: ArrowDownIcon, keys: [CHANGE_KEYS.next], onArticle: true },
  previous_change: { icon: ArrowUpIcon, keys: [CHANGE_KEYS.previous], onArticle: true },
  show_more: { icon: ListPlusIcon, keys: [] },
  refresh: { icon: RefreshCwIcon, keys: ["r"] },
  play_pause: { icon: PlayIcon, keys: ["p"] },
  skip_back: { icon: RotateCcwIcon, keys: [] },
  skip_forward: { icon: RotateCwIcon, keys: [] },
  home: { icon: HouseIcon, keys: [] },
  saved: { icon: BookmarkIcon, keys: [] },
  search: { icon: SearchIcon, keys: ["/"] },
  discover: { icon: CompassIcon, keys: [] },
  feeds: { icon: RssIcon, keys: [] },
  settings: { icon: SettingsIcon, keys: ["mod+,"] },
  topics: { icon: TagsIcon, keys: [] },
  check_updates: { icon: DownloadIcon, keys: [] },
};

const commandIds = Object.keys(fixed) as CommandId[];

/** Joins what an action does now with what never changes about it. */
export function makeCommands(
  actions: Record<CommandId, Pick<Command, "run" | "pressed"> & { enabled?: boolean }>,
): Commands {
  const entries = commandIds.map((id) => [id, { id, enabled: true, ...fixed[id], ...actions[id] }]);
  return Object.fromEntries(entries) as Commands;
}
