// 0020 (spring width became a px number), on real local D1: its own file because it runs 0020
// once per case through wrangler (about 25 starts), which alone took a third of
// migrations.test.mjs (#526).
import assert from "node:assert/strict";
import { test } from "node:test";
import { d1Exec, makeStateDir, wrangler } from "./harness.mjs";
import { executeFile, migrations, query, stages } from "./migrations-lib.mjs";

const migratedTo = stages([19]);

// 0020 (spring width became a px number): old choices map to px, Standard and anything that is
// not a whole number from 480 to 1280 is deleted (the default), a valid number and every other
// option row stay, and a re-run changes nothing.
test("spring width rows after 0020: narrow 532, wide 684, the rest valid or gone, a re-run changes nothing", () => {
  const db = migratedTo(19);
  try {
    const seeds = {
      narrow: `'"narrow"'`,
      standard: `'"standard"'`,
      wide: `'"wide"'`,
      garbage: `'"garbage"'`,
      notjson: `'garbage'`,
      fraction: `'600.5'`,
      text900: `'"900"'`,
      n900: `'900'`,
      n480: `'480'`,
      n1280: `'1280'`,
      n2000: `'2000'`,
      n479: `'479'`,
    };
    // One theme option row per case: the primary key allows one `width` per theme, so each case
    // is a theme id here, and the real spring row is added below.
    const row = (id, v) => `('theme', '${id}', 'width', ${v}, 7)`;
    d1Exec(
      db.dir,
      `INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ${Object.entries(seeds)
        .map(([id, v]) => row(id, v))
        .join(", ")}, ('theme', 'spring', 'accent', '"#123456"', 7), ('plugin', 'spring', 'width', '"wide"', 7), ('theme', 'other', 'width', '"wide"', 7)`,
    );
    const m20 = migrations.find((m) => m.n === 20);
    assert.ok(m20, "no migration 0020");
    const all = () => query(db.dir, "SELECT owner_kind, owner_id, key, value_json, updated_at FROM extension_options ORDER BY owner_kind, owner_id, key");
    // Each case in turn as the spring row: 0020 touches only theme/spring/width.
    const want = { narrow: "532", standard: null, wide: "684", garbage: null, notjson: null, fraction: null, text900: null, n900: "900", n480: "480", n1280: "1280", n2000: null, n479: null };
    for (const [id, v] of Object.entries(seeds)) {
      d1Exec(db.dir, `DELETE FROM extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'`);
      d1Exec(db.dir, `INSERT INTO extension_options (owner_kind, owner_id, key, value_json, updated_at) VALUES ${row("spring", v)}`);
      const others = all().filter((r) => !(r.owner_kind === "theme" && r.owner_id === "spring" && r.key === "width"));
      executeFile(db.dir, m20.path);
      const spring = () => query(db.dir, "SELECT value_json, updated_at FROM extension_options WHERE owner_kind = 'theme' AND owner_id = 'spring' AND key = 'width'");
      assert.deepEqual(spring(), want[id] === null ? [] : [{ value_json: want[id], updated_at: 7 }], `${id}: spring width after 0020`);
      const rest = () => all().filter((r) => !(r.owner_kind === "theme" && r.owner_id === "spring" && r.key === "width"));
      assert.deepEqual(rest(), others, `${id}: rows other than spring's width are untouched`);
      const once = all();
      executeFile(db.dir, m20.path);
      assert.deepEqual(all(), once, `${id}: a re-run changes nothing`);
    }
    // Applied through wrangler like every migration, it is recorded as 0020.
    const fresh = makeStateDir();
    try {
      wrangler(["d1", "migrations", "apply", "DB", "--local", "--persist-to", fresh.dir]);
      const names = query(fresh.dir, "SELECT name FROM d1_migrations").map((r) => r.name);
      assert.ok(names.includes("0020_spring_width_px.sql"), JSON.stringify(names));
    } finally {
      fresh.remove();
    }
  } finally {
    db.remove();
  }
});
