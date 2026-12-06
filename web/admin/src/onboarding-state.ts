/** What the owner did with the first-run checklist, kept in this browser (see onboarding.ts). */
export type Step = "site" | "lang" | "post" | "domain" | "mcp" | "backup";

export interface Saved {
  /** Steps the owner dismissed. */
  skipped: Step[];
  /** The whole list hidden. */
  hidden: boolean;
}

const key = (user: number): string => `pb.onboarding.${user}`;

export const readSaved = (user: number): Saved => {
  try {
    const v = JSON.parse(localStorage.getItem(key(user)) ?? "null") as Partial<Saved> | null;
    return { skipped: Array.isArray(v?.skipped) ? v.skipped : [], hidden: v?.hidden === true };
  } catch {
    return { skipped: [], hidden: false };
  }
};

export const writeSaved = (user: number, s: Saved): void => {
  try {
    localStorage.setItem(key(user), JSON.stringify(s));
  } catch {
    // A browser that keeps nothing: the list comes back next time, which is harmless.
  }
};
