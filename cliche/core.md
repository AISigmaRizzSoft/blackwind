# Cliché core specification

Cliché is a theme specification meant to unify UI themes between toolkits on the BlackWind desktop. RFC 2119 applies including to lowercase words.

## 1. Theme manifest
Each theme must contain a `manifest.yml` file, written in YAML 1.2. Each theme must contain fields `theme_format`, `theme_kind`, `theme_name` and `theme_id`.

Fields shall be interpreted as described below:
* `theme_format`(integer): The format version the theme was built for. This document describes version `0`, THIS VERSION IS EXPERIMENTAL AND MAY CHANGE WITHOUT INCREMENTING THE NUMBER.
* `theme_id`(string): The theme's unique identifier, installed themes must be named by their identifier.
* `theme_kind`(string): The theme's kind, as described by section 1.2
* `theme_name`(string): The theme's displayed name.
* `theme_author`(string): The theme's displayed author.
* `theme_version`(string): The theme's displayed version.
* `theme_license`(string): The theme's license.
* `theme_intended_product`(string): A product specific theme's intended product.
* `theme_thumbnail`(path): An image representing the theme in the selection menu.

Path fields in the manifest are relative to the theme directory and must not resolve to outside the theme directory, other documents may make exceptions to this rule.

A string that YAML would read as something else must be quoted, for example `theme_version: "1.10"` or `theme_name: "2077"`. The error for a missing pair of quotes should say so.

### 1.1 Installation and loading rules
Installing or loading a theme must check the following criteria in exact order, a failure means an error:
* If the theme is an archive, the archive must not unpack to more than 1 GiB or contain more than 10 000 files.
    - Paths in the archive must not resolve to outside the theme.
    - If the archive has no manifest file at the top level, and nothing there but a single directory, that directory is the theme.
* The theme must only contain regular files and directories.
* The theme must contain a manifest file at the top level, which is no larger than 1 MiB.
    - The theme's manifest file must be valid YAML and must not contain any duplicate keys, anchors or aliases.
* The theme must have an integer `theme_format` field, and that format version must be known by the implementer.
* The theme must have all required fields and all fields must have the same types as described in section 1.
    - `theme_name`, `theme_author` and `theme_intended_product` must each be at most 128 characters long.
* The theme's kind must be known by the implementer.
    - Themes failing this may have a `theme_intended_product`, the environment must display it if found.
* The theme's identifier must only contain lowercase letters, digits, dots and dashes.
    - It also must start with a lowercase letter
    - It also must be at most 128 characters long
    - It also must be a reverse domain name with at least two dots, such as `org.example.theme`. Each part between the dots must be 1 to 63 characters long and must not start or end with a dash.
* The theme must have a unique identifier in its search path, not counting itself.
* If the source is a global theme, the theme must not be a global theme itself, and its directory must have the same name as its identifier.

### 1.2 Theme kinds
* `cliche.global`: a Cliché global theme pack as specified by section 2 of this document.

Other projects may define their own kinds. Those must be named after the project, followed by a dot and the name of the kind, for example `blackwind.sounds`.

If themes of a kind can contain code, such as shaders or live wallpapers, the document that describes the kind must also describe how to run it safely.

### 1.3 On-disk layout
All implementations must read themes in the following formats:
* raw directory
* a ZIP file that conforms to ISO/IEC 21320-1
* a TAR archive in the POSIX ustar, pax or GNU format, either uncompressed or compressed with gzip (RFC 1952)

Every installed global theme is a search path of its own, for the themes embedded in it. All other themes, including the global themes themselves, are in the root search path, which is implementation defined.

Themes for an applied global theme must only be looked up in that global theme, never in another one or in the root search path. What it does not contain is implementation defined.

### 1.4 File formats
For the file types below, support for the following common formats is mandatory:
* Image: PNG, JPEG, WebP, SVG and GIF. Animated files only show the first frame unless stated otherwise.
    - Images must not be wider or higher than 8192 pixels. An implementation must check this before it decodes the image.
    - SVG files must be sandboxed: an implementation must not run scripts in them, load anything from outside the file, or expand entities that the file defines.

Other documents may also mandate format support, that shall be interpreted as in addition to the ones described above.

### 1.5 User experience
An implementation must catch identifier collision errors as special update or replace actions. The user experience of this action is implementation defined.

Unknown keys shall raise a warning.

Installing a global theme must list the embedded themes, with the option to disable them. An error in an embedded theme must only block that theme.

An undefined `theme_license` field shall default to "All Rights Reserved", an undefined `theme_author` field shall default to "Unknown", an undefined `theme_thumbnail` field shall behave in an implementation defined manner.

### 1.6 Naming
Any name for anything in the theme starting with `cliche.` is reserved for future use.

## 2. Global Themes
A global theme is a pack of themes to be registered together. An environment may let the user apply parts of it separately, but it must also allow applying as a whole.

Each embedded theme must be a directory containing a manifest.yml file at the top level. Each directory must be named after the theme's identifier. Loading rules apply. A global theme must not contain more than one theme of the same kind.

A global theme must not contain anything other than its manifest file, its thumbnail and the embedded themes. The thumbnail is the file that `theme_thumbnail` names, and must be at the top level.

A global theme has one color scheme. Other color schemes of the same design, such as a dark one, must be global themes of their own. Accent colors are not part of a theme, but a global theme may suggest one with this manifest field:
* `theme_suggested_accent`(string): The color as `"#RRGGBB"`, in hexadecimal digits. It must be quoted, because `#` begins a comment in YAML.

An environment with accent colors should offer the suggested one when the user applies the global theme. It must not change the user's accent color unless they accept that.
