/**
 * Settings > Import: moves a WordPress blog here (issue #955). This file only shows the step the
 * import is at; the import itself (session.ts) outlives the screen. Its own chunk with the engine
 * (`../import/`), loaded by settings-sections.ts.
 */
import type { Api } from "../api/client";
import { h } from "../dom";
import { t } from "../i18n";
import { sectionTop } from "../ui";
import { endingView } from "./ending";
import type { View } from "./parts";
import { chooseView, readingView } from "./pick";
import { previewView } from "./preview";
import { runningView } from "./running";
import { importSession, type Session } from "./session";

function viewOf(s: Session): View {
  switch (s.stage.at) {
    case "choose":
      return chooseView(s);
    case "reading":
      return readingView(s);
    case "preview":
      return previewView(s, s.stage);
    case "run":
      return runningView(s);
    case "end":
      return endingView(s, s.stage);
  }
}

export function mountImport(box: HTMLElement, api: Api, s: Session = importSession(api)): void {
  const { below } = sectionTop(box, t("admin.import.title"), t("admin.import.intro"));
  const place = h("div", {});
  const live = h("p", { class: "sr", role: "status" });
  below(h("div", { class: "imp" }, place, live));
  const here = (): boolean => place.isConnected;
  s.watched = here;
  let at = "";
  let view: View | undefined;
  const draw = (): void => {
    if (!here()) {
      view?.gone?.();
      return stop();
    }
    if (view && at === s.stage.at) view.update();
    else {
      const first = !view;
      const { activeElement: on } = document;
      at = s.stage.at;
      view?.gone?.();
      view = viewOf(s);
      place.replaceChildren(view.el);
      // Whoever pressed a button that is gone now goes on at the new step's heading; nobody is fetched from elsewhere.
      if (!first && (!on || on === document.body || !on.isConnected || place.contains(on))) place.querySelector<HTMLElement>("h3")?.focus({ preventScroll: at === "reading" });
    }
    const say = view.say?.() ?? "";
    if (live.textContent !== say) live.textContent = say;
  };
  const stop = s.onChange(draw);
  draw();
  void s.look();
}
