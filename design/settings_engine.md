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
- The high level tags are fixed, and what doesn't fit goes to "Apps". There are no lower level tags yet.
- All sections are in one column, sorted by title. A page only shows those with its tag, so one that is on several pages
  exists once.
- The lock screen has a subpage, because the picture for its widgets is so large.
- The main page has the global theme, the accent color and links to common settings, in this order. The first two are
  also in Appearance. `blackwind.yaml` can put more of our own sections there with the tag `main`, but apps can't.
- In a narrow window the sidebar shows only the icons. The menu button opens it over the page.
- Search looks in the names and descriptions of settings, and in the titles of sections and pages, on all pages.
- A section whose settings differ from the defaults has a "Reset" button next to its title, which asks first. It leaves
  alone what the user made or chose, such as wallpapers, layouts and shortcuts that start apps.
