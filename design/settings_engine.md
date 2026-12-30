# Configuration engine

The settings from now on should be configurable from the configuration files themselves to not have to recompile Settings every time an app's settings change. 

Each apps should build a specification of its settings sections and subpages (subpages hold sections). A section or subpage(appears as a link to it) can belong to multiple high level tags.

Each high level tag has a category in the sidebar and a page that is generated from the high level tags. You may implement lower level tags for headers inside the page. 

Each level down to the section is sorted alphabetically.

Example: the current "lock key state after logging in" panel would be a section that could go in both session and input.

## Implementation details
(fill this in when implementing)