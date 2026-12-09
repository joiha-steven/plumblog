// GENERATED from typography/tokens.toml by crates/typography (a test checks it is current).
// Do not edit: change the schema, then run `UPDATE_GENERATED=1 cargo test -p plumblog-typography`.
export interface TypographyToken {
  readonly var: string;
  readonly profile: string;
  readonly kind: string;
  readonly admin: string;
}

export const TYPOGRAPHY_TOKENS: readonly TypographyToken[] = [
  { var: '--ty-font', profile: 'families.text', kind: 'font', admin: '--w-font' },
  { var: '--ty-head-font', profile: 'families.head', kind: 'font', admin: '--w-display' },
  { var: '--ty-mono', profile: 'families.mono', kind: 'font', admin: '--w-mono' },
  { var: '--ty-size', profile: 'size_px', kind: 'length', admin: '--w-size' },
  { var: '--ty-lh', profile: 'leading', kind: 'number', admin: '--w-lh' },
  { var: '--ty-measure', profile: 'measure_em', kind: 'length', admin: '--w-measure' },
  { var: '--ty-track', profile: 'track.body', kind: 'em', admin: '--w-track' },
  { var: '--ty-h2-track', profile: 'track.h2', kind: 'em', admin: '--w-ls-h2' },
  { var: '--ty-h3-track', profile: 'track.h3', kind: 'em', admin: '--w-ls-h3' },
  { var: '--ty-strong', profile: 'weights.strong', kind: 'weight', admin: '--w-strong' },
  { var: '--ty-head', profile: 'weights.head', kind: 'weight', admin: '--w-head' },
];
