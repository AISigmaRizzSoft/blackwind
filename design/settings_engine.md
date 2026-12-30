# Configuration engine

The settings from now on should be configurable from the configuration files themselves to not have to recompile Settings every time an app's settings change. 

Each apps should build a specification of its settings sections and subpages (subpages hold sections). A section or subpage(appears as a link to it) can belong to multiple high level tags.

Each high level tag has a category in the sidebar and a page that is generated from the high level tags. You may implement lower level tags for headers inside the page. 

Each level down to the section is sorted alphabetically.

Example: the current "lock key state after logging in" panel would be a section that could go in both session and input.

## Implementation details
- Apps install `blackwind/settings/APP.yaml`, and what the user chose is in `~/.config/blackwind/apps/APP.yaml`. The
  README describes the format under "Settings of apps".
- BlackWind's own sections stay in the code of the settings window. `shell/settings/src/blackwind.yaml` places them by
  their `shell-unit`, and a copy in `~/.local/share/blackwind/settings` can give them other tags.
- The high level tags are fixed, and what doesn't fit goes to "Apps".
- The lower level tags are made by "tag sections" in the files, with `tag` and optionally `title` for a header. Sections
  with such a tag are together below it, on the pages that the tag section is on. Ours come first if they have none,
  and those of apps last, below "Apps". Each level is sorted alphabetically.
- All sections are in one column, sorted by title. A page only shows those with its tag, so one that is on several pages
  exists once.
- The lock screen and the wallpaper have subpages, because they are so large.
- The main page has the global theme, the accent color and links to common settings, in this order. The first two are
  also in Appearance. `blackwind.yaml` can put more of our own sections there with the tag `main`, but apps can't.
- In a narrow window the sidebar shows only the icons. The menu button opens it over the page.
- Search looks in the names and descriptions of settings, and in the titles of sections and pages, on all pages.
- Sections whose title says no more than the page or the group they begin have `header: false`, and show it only
  elsewhere, such as on the main page.
- Each setting that differs from its default has a "Reset" button in its line. The switches for the lock keys share a
  line and its button. Only the shortcuts can also be reset all at once, after a question, and that leaves alone those
  that start apps.
