/** The import at work, paused, or stopped by something the owner has to know. */
import { h } from "../dom";
import { num, t } from "../i18n";
import { askOver, bar, button, fileButton, heading, type View } from "./parts";
import { type Session, share } from "./session";
import { runText } from "./words";

export interface Said extends View {
  /** What a screen reader should hear now; it is told when this changes. */
  say: () => string;
}

export function runningView(s: Session): Said {
  const title = heading("imp-run", "");
  const track = bar(t("admin.import.running"));
  const count = h("p", { class: "imp-sum" });
  const text = h("p", {});
  const row = h("div", { class: "btn-row" });
  const el = h("section", { class: "sec cols", "aria-labelledby": "imp-run" }, title, track.el, count, text, row);
  const stop = button(t("admin.import.stop"), () => s.stop());
  const goOn = button(t("admin.import.go_on"), () => s.goOn(), "btn primary");
  const signin = h("a", { class: "btn", href: "/admin/signin", target: "_blank", rel: "noopener" }, t("admin.import.signin"));
  const over = button(t("admin.import.over"), (at) => askOver(at, () => void s.startOver()));
  const same = fileButton(t("admin.import.choose_same"), (file) => s.again(file));
  let shown = "";
  let said = "";
  const update = (): void => {
    if (s.stage.at !== "run") return;
    const { now } = s.stage;
    const { done, total } = share(now.counts);
    const going = (now.phase === "running" || now.phase === "waiting") && !s.signedOut;
    const code = s.signedOut ? "signed_out" : now.code;
    const words = s.signedOut ? runText({ phase: "paused", code: "signed_out", until: null }) : runText(now);
    const progress = t("admin.import.progress", { done: num(done), total: num(total) });
    title.textContent = going ? t("admin.import.running") : t("admin.import.stopped");
    // Nothing is known of the total until the saved import is read.
    count.textContent = total ? progress : "";
    track.set(total ? done / total : 0, total ? progress : undefined);
    if (text.textContent !== words) text.textContent = words;
    // Changes of state, and every tenth of the way: not each post.
    const tenth = total ? Math.floor((done / total) * 10) : 0;
    said = `${going ? "" : `${t("admin.import.stopped")}. ${words} `}${total && tenth ? t("admin.import.progress", { done: num(Math.ceil((tenth * total) / 10)), total: num(total) }) : ""}`;
    const kind = going ? "going" : code === "signed_out" ? "out" : code === "other_file" ? "file" : code === "busy" || code === "lock_lost" || code === "lock_unavailable" ? "tab" : "paused";
    if (kind !== shown) {
      const had = row.contains(document.activeElement);
      shown = kind;
      row.replaceChildren(...{ going: [stop], out: [goOn, signin, over], file: [same.button, same.input, over], tab: [goOn], paused: [goOn, over] }[kind]);
      // The pressed button is gone; the one in its place is what comes next.
      if (had) row.querySelector<HTMLElement>("button")?.focus();
    }
    for (const b of [stop, goOn, over, same.button]) b.disabled = s.busy;
  };
  update();
  return { el, update, say: () => said };
}
