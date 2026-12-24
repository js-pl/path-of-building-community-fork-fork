// Responses of the engine API (oracle/api.lua gives the same on upstream)

export type Control = {
  class: string;
  shown: boolean;
  enabled: boolean;
  label?: string;
  list?: string[];
  sel?: number;
  text?: string;
  placeholder?: string;
  multiline?: boolean;
  state?: boolean;
  val?: number;
  tooltip?: string;
  path?: string;
};

export type Popup = { title?: string; lines: string[]; buttons: { name: string; label: string; enabled: boolean }[]; controls: Control[]; minion?: MinionStats };

// The spectre library's stats of the spectre selected
export type MinionStats = {
  name: string;
  life: number;
  energyShield: number;
  armour: number;
  evasion: number;
  block: string;
  resists: string;
  movementSpeed: string;
};

export type StatRow = { 0?: string; 1?: string; gap?: boolean; center?: boolean };

export type State = {
  name: string;
  level: number;
  className: string;
  ascendClassName?: string;
  treeVersion: string;
  points: { used: number; ascendancy: number };
  pointsText?: string;
  stats: StatRow[];
  warnings: string[];
  controls: Record<string, Control>;
  popups: Popup[];
  unsaved: boolean;
  outputRevision: number;
};

export type TreeNode = {
  id: number;
  name: string;
  kind: string;
  x: number;
  y: number;
  ascendancy?: string;
  stats: string[];
  classStart?: string;
  // The node's icon in the tree's sprite sheets
  icon?: string;
  mastery?: boolean;
};

export type Connector = { a: number; b: number; ascendancy?: string; arc?: { x: number; y: number; r: number } };

export type Tree = {
  version: string;
  bounds: { minX: number; minY: number; maxX: number; maxY: number };
  nodes: TreeNode[];
  connectors: Connector[];
  classes: { id: number; name: string; ascendancies: { id: number; name: string }[] }[];
};

export type TreeState = {
  alloc: number[];
  granted: number[];
  masteries: Record<string, number>;
  classId: number;
  ascendClassId: number;
  ascendancy?: string;
  secondaryAscendancy?: string;
};

// How a tree differs from the one compared with: `added` is allocated only
// in the other, `removed` only in this one; `only` is what this tree lacks
export type TreeChange = "added" | "removed" | "changed";
export type CompareTree = {
  nodes: Record<string, TreeChange>;
  connectors: [number, number, TreeChange][];
  only: { nodes: TreeNode[]; connectors: Connector[] };
};

export type TooltipLine = { size?: number; text?: string; separator?: boolean };

export type NodePower = {
  combined: boolean;
  max: { single?: number; offence?: number; defence?: number };
  nodes: Record<string, { single?: number; offence?: number; defence?: number; path?: number }>;
};

export type Gem = {
  name: string;
  level: number;
  quality: number;
  qualityId: string;
  enabled: boolean;
  color?: string;
  error?: string;
  support: boolean;
  count?: number;
};

export type SocketGroup = {
  label?: string;
  displayLabel?: string;
  slot?: string;
  enabled: boolean;
  includeInFullDPS: boolean;
  imbuedSupport?: string;
  source?: string;
  gems: Gem[];
};

export type Skills = {
  groups: SocketGroup[];
  mainSocketGroup: number;
  slots: string[];
  skillSets: { id: number; title: string }[];
  activeSkillSet: number;
};

export type Item = { id: number; name: string; title?: string; baseName?: string; rarity: string; type: string; raw: string };

export type ItemSlot = { name: string; label: string; shown: boolean; item?: number; nodeId?: number; candidates: number[] };

export type Items = {
  items: Item[];
  slots: ItemSlot[];
  itemSets: { id: number; title: string }[];
  activeItemSet: number;
};

type Named = { id: string; label: string };

export type TradeOptions = {
  listed: Named[];
  currencies: Named[];
  realms: Named[];
  stats: { stat: string; label: string }[];
  statWeights: { stat: string; weight: number }[];
};

export type TradeStat = { line: string; weight: number; gain: number; tradeId: string };

export type TradeLink = { url: string; minWeight: number; stats: TradeStat[]; leftOut: TradeStat[] };

export type ConfigVar = Control & { var: string; value: unknown };

export type Config = {
  sections: { label: string; col?: number; vars: ConfigVar[] }[];
  configSets: { id: number; title: string }[];
  activeConfigSet: number;
};

export type CalcCell = { text?: string; breakdown?: number[]; control?: string };

export type Calcs = {
  sections: {
    id: string;
    group: number;
    color: string;
    subs: { label: string; extra?: string; collapsed?: boolean; rows: { label?: string; color?: string; cells: CalcCell[] }[] }[];
  }[];
  showMinion: boolean;
};

export type Breakdown = {
  sections: (
    | { type: "text"; label?: string; lines: string[] }
    | { type: "table"; label?: string; footer?: string; cols: { key: string; label: string }[]; rows: Record<string, string>[] }
  )[];
};

export type DisplayItem = { item?: Item; existing?: boolean; lines?: TooltipLine[]; controls?: Control[] };

// The Compare tab: `p` is the open build's side, `c` the other build's

// `loadout`: the build compared with is another loadout of the open one
export type Compare = { name: string; builds: string[]; active?: number; controls?: Record<string, Control>; loadout?: { mine: string; theirs: string } };

// What bringing each part of a loadout over to the open one would change
export type BringOverPlan = { from: string; to: string; parts: { part: string; can: boolean; notes: string[] }[] };

// Label, both values and, where they differ, the difference; or a gap
export type CompareSummary = { stats: (string[] | { gap: true })[] };

// A gem's `links` are the ones it supports or is supported by, from 1
export type CompareGroup = { label: string; gems: { text: string; links?: number[] }[] };
export type CompareSkills = { pairs: { p?: CompareGroup; c?: CompareGroup }[] };

export type CompareItem = { name: string; lines: string[]; unallocated?: boolean };
export type CompareItems = { slots: { label: string; slot: string; missing?: boolean; diff: string; p?: CompareItem; c?: CompareItem }[] };

export type CompareOption = { state?: boolean; text?: string; list?: string[]; sel?: number; tooltip?: string };
export type CompareConfig = {
  sections: { label: string; col?: number; diffs: number; rows: { var: string; label: string; diff?: boolean; p: CompareOption; c: CompareOption }[] }[];
};

export type CompareCalcs = {
  controls: Record<string, Control>;
  info: { label: string; p?: string; c?: string; breakdown?: string }[];
  sections: {
    id: string;
    group: number;
    color: string;
    subs: { label: string; extra?: [string, string]; rows: { label: string; color?: string; p?: string; c?: string; cell: number[] }[] }[];
  }[];
};

export type PowerRow = {
  category: string;
  color: string;
  name: string;
  node?: number;
  slot?: string;
  impact: number;
  text: string;
  points?: number;
  perPoint?: number;
  perPointText?: string;
};
