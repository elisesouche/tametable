export interface Summary {
  id: string;
  kind: string;
  title: string;
  aliases: string[];
  tags: string[];
  parent: string | null;
  path: string;
  hash: string;
}

export interface Link {
  target: string;
  heading: string | null;
  alias: string | null;
  embed: boolean;
}

export interface Ref {
  key: string;
  target: string;
  label: string | null;
}

export interface Heading {
  level: number;
  text: string;
  line: number;
}

export interface FullRecord extends Summary {
  fields: Record<string, unknown>;
  frontmatter_error: string | null;
  links: Link[];
  refs: Ref[];
  headings: Heading[];
  children: string[];
  attachments: string[];
}

export interface KindDef {
  name: string;
  dir: string;
  label: string;
  refs: string[];
  fields: { key: string; label?: string }[];
}

export interface Config {
  game: string;
  kind: KindDef[];
}

export interface SceneGraph {
  nodes: { id: string; title: string; act: unknown; status: string | null }[];
  edges: { from: string; to: string; label: string | null }[];
}

export interface PlaceFeature {
  type: 'Feature';
  geometry: { type: 'Point'; coordinates: [number, number] };
  properties: {
    id: string;
    title: string;
    kind: string;
    address: string | null;
    related: { id: string; title: string; kind: string }[];
  };
}

export type Issue =
  | { type: 'config-error'; error: string }
  | { type: 'broken-link'; from: string; target: string }
  | { type: 'duplicate-id'; id: string; paths: string[] }
  | { type: 'outside-layout'; path: string }
  | { type: 'orphan-folder'; path: string }
  | { type: 'frontmatter-error'; id: string; error: string }
  | { type: 'cycle'; ids: string[] }
  | { type: 'isolated-scene'; id: string };

export interface LinkEdge {
  from: string;
  to: string;
}

/** A plain-text mention of a record that is not a link yet (`/api/mentions`). */
export interface Mention {
  from: string;
  /** Byte range in `from`'s file: echo it back to link the mention. */
  start: number;
  end: number;
  line: number;
  before: string;
  text: string;
  after: string;
}
