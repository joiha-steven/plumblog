/** True in `scripts/admin-build --dev`: the client talks to api/mock.ts, not the Worker. */
declare const MOCK: boolean;

/** `{lang: {area: hash}}` of this build's UI text area files, `i18n/<lang>/<area>-<hash>.js` (scripts/admin-build). */
declare const AREA_HASHES: Record<string, Record<string, string>>;

/** Text fixtures (a post's Markdown) load as strings (esbuild --loader:.txt=text). */
declare module "*.txt" {
  const text: string;
  export default text;
}
