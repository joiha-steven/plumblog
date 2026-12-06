// The rule behind the "?" (docs/decisions/2026-12-06-help-pattern.md), checked per control: every control a
// person can change is described by a visible hint or a help text, and where it has both the "?" opens
// something the hint does not already say. A new option that ships without either fails here.

/** What is wrong with the controls under `root`; empty when all is well. */
export function helpProblems(root) {
  const doc = root.ownerDocument;
  const problems = [];
  const controls = [...root.querySelectorAll("input, select, textarea, .seg button")].filter(
    (c) => c.type !== "hidden" && c.type !== "file" && !c.closest(".help-panel") && !c.closest("[hidden]"),
  );
  for (const c of controls) {
    const name = c.id || c.name || c.getAttribute("aria-label") || c.textContent.trim() || c.className;
    // A group (a segmented choice, a list of checkboxes) carries the description for its members.
    const host = c.closest("[aria-describedby]");
    if (!host) {
      problems.push(`${name}: not described by a hint or a help text`);
      continue;
    }
    const ids = host.getAttribute("aria-describedby").split(/\s+/).filter(Boolean);
    const hint = ids.map((i) => doc.getElementById(i)).find((e) => e?.classList.contains("hint"));
    const help = ids.map((i) => doc.getElementById(i)).find((e) => e?.classList.contains("help-panel"));
    if (!hint && !help) {
      problems.push(`${name}: its aria-describedby points at no hint or help text`);
      continue;
    }
    if (help && !root.querySelector(`button.help-btn[aria-controls="${help.id}"]`)) problems.push(`${name}: help text without its "?" button`);
    if (hint && help) {
      const a = hint.textContent.trim().toLowerCase();
      const b = help.textContent.trim().toLowerCase();
      if (a === b || a.includes(b) || b.includes(a)) problems.push(`${name}: the help repeats the hint`);
    }
  }
  // Every "?" opens a panel that exists, hidden until asked for.
  for (const b of root.querySelectorAll("button.help-btn")) {
    const panel = doc.getElementById(b.getAttribute("aria-controls"));
    if (!panel) problems.push(`${b.id}: controls a panel that is not there`);
    else if (panel.hidden !== true) problems.push(`${b.id}: its panel is open before anyone asked`);
  }
  return [...new Set(problems)];
}
