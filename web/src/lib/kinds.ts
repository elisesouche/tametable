// Colours per record kind, shared by the record graph and the map.
// Modus Operandi accents (the user's Emacs theme).
const KIND_COLORS: Record<string, string> = {
  campaign: '#000000', scene: '#721045', place: '#006800', character: '#0031a9', pc: '#884900',
  faction: '#a60000', item: '#7a4f2f', session: '#005e8b', note: '#595959', handout: '#531ab6',
};

export const kindColor = (kind: string) => KIND_COLORS[kind] ?? '#9f9f9f';
