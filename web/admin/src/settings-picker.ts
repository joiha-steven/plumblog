/**
 * The media picker of the site icon and social image fields, loaded on the first "Choose from
 * Media" click so Settings does not fetch the library (and the media helpers it needs) up front.
 * It reaches `icons` as well as `dom` and `i18n`: a lazy entry that reached only the last two
 * would make the bundler split the shell's icon module into a file of its own (one more request
 * on every admin page).
 */
export { libraryContent } from "./editor/library";
export { hasIcon } from "./icons";
