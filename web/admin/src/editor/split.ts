/** The editor's two sides: the writing pane, the divider and the preview, kept in step. */
import type { EditorView } from "@codemirror/view";
import { h } from "../dom";
import { createDivider } from "./divider";
import { createFollow } from "./follow";
import { type PreviewOpts, createPreview } from "./preview";

export type SplitOpts = Omit<PreviewOpts, "place" | "moved"> & {
  write: HTMLElement;
  tools: HTMLElement;
  /** Read after the screen is drawn: the editor does not exist yet when this is made. */
  view: () => EditorView;
};

export function createSplit(o: SplitOpts) {
  const on = () => o.write.closest<HTMLElement>(".ed")?.dataset["mode"] === "split";
  const follow = createFollow({ write: o.write, tools: o.tools, view: o.view, on, send: (p) => pv.follow(p) });
  const pv = createPreview({ ...o, place: follow.place, moved: follow.moved });
  const divider = createDivider(() => body, o.user);
  // The landmark the writing sits in.
  const body: HTMLElement = h("main", { class: "ed-body" }, o.write, divider.el, pv.pane);
  const resize = typeof ResizeObserver === "function" ? new ResizeObserver(divider.apply) : undefined;
  resize?.observe(body);
  const dispose = () => {
    resize?.disconnect();
    follow.dispose();
    pv.dispose();
  };
  return { body, request: pv.request, dispose };
}
