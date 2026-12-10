/** True in `scripts/admin-build --dev`: the client talks to api/mock.ts, not the Worker. */
declare const MOCK: boolean;

/** The workspace version (Cargo.toml), injected by scripts/admin-build; absent in tests, which build without it. */
declare const APP_VERSION: string;

/** This build's UI text area files, `i18n/<lang>/<area>-<hash>.js`: its languages, and one hash per area shared by all of them (tools/admin-areas.mjs). */
declare const AREA_HASHES: { langs: string[]; areas: Record<string, string> };

/** Text fixtures (a post's Markdown) load as strings (esbuild --loader:.txt=text). */
declare module "*.txt" {
  const text: string;
  export default text;
}

/** This build's page sheets, `css/<name>-<hash>.css`: one hash per name (scripts/admin-build); absent in tests. */
declare const SHEET_HASHES: Record<string, string>;
