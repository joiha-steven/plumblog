import { packageRef } from "./packages.mjs";
import { Fail } from "./packages-check.mjs";

const THEME = "kind = 'theme'";
const rowIs = (n, status) => `EXISTS (SELECT 1 FROM packages WHERE ${THEME} AND id = ?${n} AND version = ?${n + 1} AND status = '${status}')`;
const none = (status) => `NOT EXISTS (SELECT 1 FROM packages WHERE ${THEME} AND status = '${status}')`;
const names = (n) => `EXISTS (SELECT 1 FROM site WHERE id = 1 AND theme_package = ?${n})`;

function steps(id, failing, from, pushed, ref) {
  const ready = from ? rowIs(3, "previous") : none("previous");
  const free = none("active");
  const out = [
    [`UPDATE packages SET status = 'installed' WHERE ${THEME} AND id = ?1 AND status = 'active' AND ${names(2)} AND ${ready}`, from ? [id, failing, ...from] : [id, failing]],
  ];
  if (from) out.push([`UPDATE packages SET status = 'active' WHERE ${THEME} AND id = ?1 AND version = ?2 AND status = 'previous' AND ${names(3)} AND ${free}`, [...from, failing]]);
  if (pushed) out.push([`UPDATE packages SET status = 'previous' WHERE ${THEME} AND id = ?1 AND version = ?2 AND status = 'installed' AND ${names(3)} AND ${from ? rowIs(4, "active") : free}`, [...pushed, failing, ...(from ?? [])]]);
  out.push([`UPDATE site SET theme_package = ?2, content_version = content_version + 1 WHERE id = 1 AND theme_package = ?1 AND ${from ? rowIs(3, "active") : free}`, from ? [failing, ref, ...from] : [failing, ref]]);
  return out;
}

const pair = (j, a, b) => (typeof j[a] === "string" && typeof j[b] === "string" ? [j[a], j[b]] : null);

async function run(DB, MEDIA, kit, id, failing, from, pushed, what) {
  const back = from && (await kit.packageRow(DB, "theme", ...from).then((r) => r && packageRef("theme", r.id, r.version, r.hash)));
  if (from && !back) throw new Fail("package.revert_failed", `theme ${from[0]}@${from[1]} is not installed`);
  const list = steps(id, failing, from, pushed, back ? back.value : null).map(([sql, bound]) => DB.prepare(sql).bind(...bound));
  const out = await DB.batch(list).catch((e) => {
    throw new Fail("package.revert_failed", `switching back ${what}: ${e?.message ?? e}`);
  });
  const reverted = out.at(-1)?.meta?.changes === 1;
  const kept = reverted ? false : (await DB.prepare("SELECT theme_package FROM site WHERE id = 1").all()).results[0]?.theme_package === failing;
  return { body: await kit.listJson(DB, MEDIA), reverted, kept };
}

export async function updateRevert({ json: j }, { DB, MEDIA }, kit) {
  const [id, from, failing] = [j?.id, j?.from, j?.failing];
  if (![id, from, failing].every((v) => typeof v === "string")) throw new Fail("internal", "packages: update_revert needs id, from and failing");
  return run(DB, MEDIA, kit, id, failing, [id, from], pair(j, "pushed_id", "pushed_version"), `to ${id}@${from}`);
}

export async function useRevert({ json: j }, { DB, MEDIA }, kit) {
  const [id, version, ref] = [j?.id, j?.version, j?.ref];
  if (![id, version, ref].every((v) => typeof v === "string")) throw new Fail("internal", "packages: use_revert needs id, version and ref");
  return run(DB, MEDIA, kit, id, ref, pair(j, "from_id", "from_version"), pair(j, "pushed_id", "pushed_version"), `from ${id}@${version}`);
}
