#!/usr/bin/env python3
# SPDX-License-Identifier: LGPL-2.1-or-later
"""Write the parts of a GTK library that follow from its interface description.

    generate.py NAMESPACE OUT_FOLDER PARTS

Reads the GIR file that comes with the real library and writes, for every type
in it, what doesn't depend on how it works inside:

- enumerations, flags, boxed types, interfaces and classes, with their
  properties and signals, so that GtkBuilder and other languages find them
- a structure for each class with a field for each property
- functions that only get or set a property, create an object from properties, or
  call a function in a class or interface

All these functions are weak, so defining one by hand replaces it. A class can
also have any of these, which are found by name (here for GtkLabel):

    void gtk_label__class_init(GtkLabelClass *)   after the generated part
    void gtk_label__init(GtkLabel *)              properties have their defaults
    void gtk_label__changed(GtkLabel *, int prop) a property has another value
    void gtk_label__finalize(GtkLabel *)          before the fields are freed
    void gtk_label__editable(GtkEditableInterface *)   fill in an interface

and more fields, by defining GTK_LABEL_FIELDS in fields.h. GTK_LABEL_P(label) is
the structure, and P_GTK_LABEL_XALIGN is the number of a property.
"""
import os
import re
import sys
import xml.etree.ElementTree as ET

CORE = "{http://www.gtk.org/introspection/core/1.0}"
CNS = "{http://www.gtk.org/introspection/c/1.0}"
GLIB = "{http://www.gtk.org/introspection/glib/1.0}"
GIRS = "/usr/share/gir-1.0/"
VERSIONS = {"Gtk": "4.0", "Gdk": "4.0", "Gsk": "4.0", "Adw": "1", "Pango": "1.0", "Gio": "2.0",
            "GObject": "2.0", "GdkPixbuf": "2.0", "Graphene": "1.0"}
NUMBERS = {"gboolean": "boolean", "gint": "int", "guint": "uint", "gint64": "int64", "guint64": "uint64",
           "gfloat": "float", "gdouble": "double", "gulong": "ulong", "glong": "long"}
LIMITS = {"gint": "G_MININT, G_MAXINT", "guint": "0, G_MAXUINT", "gint64": "G_MININT64, G_MAXINT64",
          "guint64": "0, G_MAXUINT64", "gfloat": "-G_MAXFLOAT, G_MAXFLOAT", "gdouble": "-G_MAXDOUBLE, G_MAXDOUBLE"}
# These know each other, so one of the two can't hold on to the other.
WEAK = {("GtkWidget", "parent"), ("GtkWidget", "root"), ("GtkWindow", "transient-for"), ("GtkWindow", "focus-widget"),
        ("GtkWindow", "default-widget"), ("GtkWindow", "application"), ("GtkLabel", "mnemonic-widget"),
        ("GtkEventController", "widget"), ("GtkApplication", "active-window"), ("GtkStackSwitcher", "x"),
        ("GtkATContext", "accessible"), ("AdwApplicationWindow", "visible-dialog"), ("AdwWindow", "visible-dialog"),
        ("GdkSurface", "display"), ("GdkPopup", "parent"), ("GdkDevice", "display"), ("GdkSeat", "display"),
        ("GdkClipboard", "display"), ("GdkCairoContext", "x"), ("GdkDrawContext", "display"),
        ("GdkDrawContext", "surface"), ("GtkStyleContext", "display"), ("GtkInscription", "x"),
        ("GtkLayoutChild", "layout-manager"), ("GtkLayoutChild", "child-widget")}
# Properties for a widget that is directly in the one that has it.
CHILDREN = {"child", "start-child", "end-child", "center-widget", "start-widget", "end-widget"}
EDITABLE = {"cursor-position", "editable", "enable-undo", "max-width-chars", "selection-bound", "text", "width-chars",
            "xalign"}
INDIRECT = {"GtkListItem", "GtkListHeader", "GtkColumnViewCell", "GtkScrolledWindow", "GtkPopover", "GtkSearchBar", "GtkExpander", "GtkMenuButton", "GtkStackPage",
            "GtkOverlayLayout"}
# Not GObjects, so they are written by hand, or not in the headers.
OWN_KIND = {"GskNglRenderer", "GskBroadwayRenderer", "GtkExpression", "GskRenderNode", "GdkEvent", "GtkParamSpecExpression"}


class Space:
    """A namespace, and what is in it by name."""
    known = {}

    def __init__(self, name):
        root = ET.parse(f"{GIRS}{name}-{VERSIONS[name]}.gir").getroot().find(CORE + "namespace")
        self.name, self.root = name, root
        self.things = {k.get("name"): k for k in root if k.get("name")}

    @classmethod
    def get(cls, name):
        if name not in cls.known:
            cls.known[name] = cls(name)
        return cls.known[name]


def own_fields_of(big):
    """The fields in fields.h for a class, such as GTK_LABEL, and their types."""
    text = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "fields.h")).read().replace("\\\n", " ")
    line = re.search(rf"^#define {big}_FIELDS (.*)$", text, re.M)
    fields = {}
    for part in line[1].split(";") if line else []:
        first, *more = part.split(",")
        m = re.match(r"\s*(.*?)(\**)\s*(\w+)\s*([\[:].*)?$", first)
        if not m:
            continue
        base = {"int": "gint"}.get(m[1].strip(), m[1].strip())
        for stars, name, rest in [(m[2], m[3], m[4])] + [re.match(r"\s*(\**)(\w+)\s*(.*)", f).groups() for f in more]:
            # Arrays and single bits are never the same as a property.
            fields[name] = "" if rest else f"{base} {stars}".strip()
    return fields


def tag(e):
    return e.tag.split("}")[1]


def ctype(e):
    return e.get(CNS + "type") or e.get(GLIB + "type-name")


def under(name):
    return name.replace("-", "_")


def lower(e):
    """gtk_label for GtkLabel."""
    return e.get(GLIB + "get-type")[:-len("_get_type")]


def find(name, space):
    """Look up a type by the name another one uses for it."""
    if name is None:
        return None, space
    at, _, rest = name.rpartition(".")
    if at and at not in VERSIONS:
        return None, space
    s = Space.get(at) if at else space
    return s.things.get(rest), s


def parent_of(e, space):
    return find(e.get("parent"), space)


def is_a(e, space, name):
    while e is not None:
        if ctype(e) == name:
            return True
        e, space = parent_of(e, space)
    return False


class Kind:
    """How to hold, copy and compare the values of a property."""

    def __init__(self, element, space, weak=False):
        t = element.find(CORE + "type")
        name = t.get("name") if t is not None else None
        self.weak = weak
        found, at = find(name, space) if name not in NUMBERS else (None, space)
        what = tag(found) if found is not None else None
        self.gtype = found.get(GLIB + "get-type") if found is not None else None
        self.gtype = self.gtype and ("G_TYPE_OBJECT" if self.gtype == "intern" else self.gtype + "()")
        if name in NUMBERS:
            self.how, self.c = NUMBERS[name], name
            self.limits = LIMITS.get(name)
        elif name in ("utf8", "filename"):
            self.how, self.c = "string", "char *"
        elif name in ("GType", "GObject.Type"):
            self.how, self.c = "gtype", "GType"
        elif t is None:
            self.how, self.c, self.gtype = "boxed", "char **", "G_TYPE_STRV"
        elif name == "GLib.Variant":
            self.how, self.c = "variant", "GVariant *"
        elif name == "GLib.Error":
            self.how, self.c, self.gtype = "boxed", "GError *", "G_TYPE_ERROR"
        elif name == "GLib.Bytes":
            self.how, self.c, self.gtype = "boxed", "GBytes *", "G_TYPE_BYTES"
        elif name == "GLib.DateTime":
            self.how, self.c, self.gtype = "boxed", "GDateTime *", "G_TYPE_DATE_TIME"
        elif name == "cairo.Context":
            self.how, self.c, self.gtype = "boxed", "cairo_t *", "cairo_gobject_context_get_type()"
        elif found is not None and ctype(found) == "GtkExpression":
            self.how, self.c = "expression", "GtkExpression *"
        elif what in ("class", "interface"):
            self.how, self.c = "object", ctype(found) + " *"
        elif what == "enumeration":
            self.how, self.c = "enum", ctype(found)
        elif what == "bitfield":
            self.how, self.c = "flags", ctype(found)
        elif what == "record" and self.gtype:
            self.how, self.c = "boxed", ctype(found) + " *"
        else:
            self.how, self.c = "pointer", "gpointer"
        self.number = self.how in list(NUMBERS.values()) + ["enum", "flags", "gtype"]
        self.first = found.find(CORE + "member").get(CNS + "identifier") if self.how == "enum" else None

    def spec(self, name, flags, default):
        start = f'"{name}", "{name}", NULL'
        how = self.how
        if how == "boolean":
            return f"g_param_spec_boolean({start}, {default or 'FALSE'}, {flags})"
        if self.number and how not in ("enum", "flags", "gtype"):
            if name == "invisible-char":
                return f"g_param_spec_unichar({start}, {default or 0}, {flags})"
            return f"g_param_spec_{how}({start}, {self.limits}, {default or 0}, {flags})"
        if how == "gtype":
            return f"g_param_spec_gtype({start}, G_TYPE_NONE, {flags})"
        if how in ("enum", "flags"):
            return f"g_param_spec_{how}({start}, {self.gtype}, {default or self.first or 0}, {flags})"
        if how == "string":
            text = "NULL" if default in (None, "NULL") else '"' + default.replace('"', '\\"') + '"'
            return f"g_param_spec_string({start}, {text}, {flags})"
        if how == "variant":
            return f"g_param_spec_variant({start}, G_VARIANT_TYPE_ANY, NULL, {flags})"
        if how == "expression":
            return f"gtk_param_spec_expression({start}, {flags})"
        if how == "pointer":
            return f"g_param_spec_pointer({start}, {flags})"
        return f"g_param_spec_{how}({start}, {self.gtype}, {flags})"

    def default(self, value):
        if value in (None, "NULL") or value in ("0", "FALSE", "0.000000"):
            return self.first if value is None else None
        return 'g_strdup("' + value.replace('"', '\\"') + '")' if self.how == "string" else value

    def same(self, a, b):
        return f"g_strcmp0({a}, {b}) == 0" if self.how == "string" else f"{a} == {b}"

    def copy(self, v):
        if self.weak:
            return v
        return {"string": f"g_strdup({v})", "object": f"({v} ? {'g_object_ref' if self.c == 'GObject *' else 'g_object_ref_sink'}({v}) : NULL)",
                "boxed": f"({v} ? g_boxed_copy({self.gtype}, {v}) : NULL)",
                "variant": f"({v} ? g_variant_ref_sink({v}) : NULL)",
                "expression": f"({v} ? gtk_expression_ref({v}) : NULL)"}.get(self.how, v)

    def free(self, v):
        if self.weak:
            return None
        return {"string": f"g_free({v})", "object": f"if ({v}) g_object_unref({v})",
                "boxed": f"if ({v}) g_boxed_free({self.gtype}, {v})", "variant": f"if ({v}) g_variant_unref({v})",
                "expression": f"if ({v}) gtk_expression_unref({v})"}.get(self.how)

    def value(self, verb):
        """The function that gets from or sets a GValue."""
        return f"gtk_value_{verb}_expression" if self.how == "expression" else f"g_value_{verb}_{self.how}"


class Property:
    def __init__(self, e, space, owner, override=False):
        self.name, self.field, self.override = e.get("name"), under(e.get("name")), override
        if self.field in ("default", "register", "inline"):
            self.field += "_"
        self.kind = Kind(e, space, (ctype(owner), self.name) in WEAK)
        self.default = e.get("default-value")
        self.readable, self.writable = e.get("readable") != "0", e.get("writable") == "1"
        self.once = e.get("construct-only") == "1"
        flags = ["G_PARAM_STATIC_STRINGS"]
        flags += ["G_PARAM_READABLE"] if self.readable else []
        flags += ["G_PARAM_WRITABLE", "G_PARAM_EXPLICIT_NOTIFY"] if self.writable else []
        flags += ["G_PARAM_CONSTRUCT"] if e.get("construct") == "1" and not self.once else []
        flags += ["G_PARAM_CONSTRUCT_ONLY"] if self.once else []
        flags += ["G_PARAM_DEPRECATED"] if e.get("deprecated") == "1" else []
        self.flags = " | ".join(flags)
        self.getter = self.setter = None
        self.number = "P_" + owner_macro(owner) + "_" + self.field.upper().rstrip("_")
        methods = {m.get("name"): m for m in owner.findall(CORE + "method")}
        # A getter may say which property it is for, or the other way around.
        self.get_method = methods.get(e.get("getter"))
        self.set_method = methods.get(e.get("setter"))

    def spec(self):
        return self.kind.spec(self.name, self.flags, self.default)


def owner_macro(e):
    return lower(e).upper()


def params(m):
    p = m.find(CORE + "parameters")
    return [] if p is None else p.findall(CORE + "parameter")


def type_of(e):
    """The type of a parameter or result in C, or None if it is something complicated."""
    t = e.find(CORE + "type")
    if t is None:
        t = e.find(CORE + "array")
    return None if t is None else t.get(CNS + "type")


def signature(m, own):
    """The parameters of a method in C, and their names. None if that can't be told."""
    out, names = [own], ["self"]
    for p in params(m):
        t = type_of(p)
        if t is None or p.get("name") == "...":
            return None
        t = t.replace("GError**", "GError **")
        out.append(f"{t} {p.get('name')}_")
        names.append(p.get("name") + "_")
    if m.get("throws") == "1":
        out.append("GError **error_")
        names.append("error_")
    return ", ".join(out), ", ".join(names)


class Writer:
    def __init__(self, space, folder, parts):
        self.space, self.folder, self.parts = space, folder, parts
        self.head, self.structs = [], []
        self.done = set()
        self.includes = '#include "common.h"\n'

    def complete(self, e):
        """The class structure of a class, or of the closest parent that has one in the headers."""
        s = self.space
        while e is not None:
            record, _ = find(e.get(GLIB + "type-struct"), s)
            if record is not None and record.findall(CORE + "field"):
                return ctype(record)
            e, s = parent_of(e, s)
        return "GObjectClass"

    # Kinds of types.

    def enumeration(self, e):
        name, kind = ctype(e), "enum" if tag(e) == "enumeration" else "flags"
        if e.get(GLIB + "get-type"):
            self.out.append(f"GType {e.get(GLIB + 'get-type')}(void) {{\n    static GType type;\n"
                            "    if (g_once_init_enter(&type)) {\n"
                            f"        static const G{kind.capitalize()}Value values[] = {{")
            for m in e.findall(CORE + "member"):
                c = m.get(CNS + "identifier")
                self.out.append(f'            {{ {c}, "{c}", "{m.get(GLIB + "nick")}" }},')
            self.out.append("            { 0, NULL, NULL },\n        };\n        GType t = "
                            f'g_{kind}_register_static("{name}", values);\n'
                            "        g_once_init_leave(&type, t);\n    }\n    return type;\n}\n")
        if e.get(GLIB + "error-domain"):
            domain = e.get(GLIB + "error-domain")
            self.out.append(f"G_DEFINE_QUARK({domain}, {under(domain).removesuffix('_quark')})\n")

    def boxed(self, e):
        methods = {m.get("name"): m.get(CNS + "identifier") for m in e.findall(CORE + "method")}
        copy, free = methods.get("ref") or methods.get("copy"), methods.get("unref") or methods.get("free")
        if e.get(CNS + "type") in ("GtkTreeIter", "GdkRGBA", "GdkRectangle", "GtkBorder", "GtkRequisition") or not copy:
            return
        name = ctype(e)
        self.out.append(f"G_DEFINE_BOXED_TYPE({name}, {lower(e)}, {copy}, {free})\n")

    def signals(self, e, record, struct):
        fields = {f.get("name") for f in record.findall(CORE + "field") if f.find(CORE + "callback") is not None} \
            if record is not None else set()
        for s in e.findall(GLIB + "signal"):
            name, field = s.get("name"), under(s.get("name"))
            flags = {"first": "G_SIGNAL_RUN_FIRST", "cleanup": "G_SIGNAL_RUN_CLEANUP"}
            flags = [flags.get(s.get("when"), "G_SIGNAL_RUN_LAST")]
            for a, f in (("no-recurse", "NO_RECURSE"), ("detailed", "DETAILED"), ("action", "ACTION"),
                         ("no-hooks", "NO_HOOKS")):
                flags += [f"G_SIGNAL_{f}"] if s.get(a) == "1" else []
            types = [self.gtype(p) for p in params(s)]
            # Handlers change these for the ones after them.
            types = [t + " | G_SIGNAL_TYPE_STATIC_SCOPE" if t in ("gtk_text_iter_get_type()", "gtk_tree_iter_get_type()") else t
                     for t in types]
            result = self.gtype(s.find(CORE + "return-value"))
            offset = f"G_STRUCT_OFFSET({struct}, {field})" if field in fields else "0"
            stop = "gtk_true_handled" if result == "G_TYPE_BOOLEAN" else "NULL"
            self.out.append(f'    g_signal_new("{name}", G_TYPE_FROM_CLASS(c), {" | ".join(flags)}, {offset}, {stop}, '
                            f"NULL, NULL,\n                 {result}, {len(types)}{''.join(', ' + t for t in types)});")

    def gtype(self, p):
        t = p.find(CORE + "type")
        if t is not None and t.get("name") == "none":
            return "G_TYPE_NONE"
        k = Kind(p, self.space)
        c = type_of(p) or ""
        if k.number and c.endswith("*") or p.get("direction", "in") != "in":
            return "G_TYPE_POINTER"
        simple = {"string": "G_TYPE_STRING", "gtype": "G_TYPE_GTYPE", "variant": "G_TYPE_VARIANT",
                  "pointer": "G_TYPE_POINTER", "expression": "GTK_TYPE_EXPRESSION"}
        if k.how in simple:
            return simple[k.how]
        return k.gtype or f"G_TYPE_{k.how.upper()}"

    def calls(self, e, record, macro):
        """Functions that only call one in the class or interface."""
        virtual = {v.get("name"): v for v in e.findall(CORE + "virtual-method")}
        fields = {f.get("name") for f in record.findall(CORE + "field") if f.find(CORE + "callback") is not None} \
            if record is not None else set()
        for m in e.findall(CORE + "method"):
            field = next((v.get("name") for v in virtual.values() if v.get("invoker") == m.get("name")), None)
            field = field or (m.get("name") if m.get("name") in virtual else None)
            r = type_of(m.find(CORE + "return-value"))
            s = signature(m, f"{ctype(e)} *self")
            if field not in fields or s is None or r is None or m.get(CNS + "identifier") in self.done:
                continue
            if len(params(m)) != len(params(virtual[field])):
                continue
            self.done.add(m.get(CNS + "identifier"))
            call = f"{macro}(self)->{field}"
            back = "" if r == "void" else "return "
            nothing = "return;" if r == "void" else f"return ({r}) 0;"
            self.out.append(f"WEAK {r} {m.get(CNS + 'identifier')}({s[0]}) {{\n"
                            f"    if (!{call}) {nothing}\n    {back}{call}({s[1]});\n}}\n")

    def interface(self, e):
        low, name = lower(e), ctype(e)
        record, _ = find(e.get(GLIB + "type-struct"), self.space)
        complete = record is not None and record.findall(CORE + "field")
        struct = ctype(record) if complete else "GTypeInterface"
        self.head.append(f"void {low}__default_init({struct} *) HOOK;")
        self.out.append(f"static void {low}__describe({struct} *c) {{")
        for p in [Property(p, self.space, e) for p in e.findall(CORE + "property")]:
            self.out.append(f"    g_object_interface_install_property(c, {p.spec()});")
        self.signals(e, record, struct)
        self.out.append(f"    if ({low}__default_init) {low}__default_init(c);\n}}\n")
        needs = [find(p.get("name"), self.space)[0] for p in e.findall(CORE + "prerequisite")]
        needs = [n.get(GLIB + "get-type") for n in needs if n is not None and n.get(GLIB + "get-type")]
        needs = ["G_TYPE_OBJECT" if n in ("intern", "g_object_get_type") else n + "()" for n in needs] or ["G_TYPE_OBJECT"]
        self.out.append(f"GType {low}_get_type(void) {{\n    static GType type;\n    if (g_once_init_enter(&type)) {{\n"
                        f'        GType t = g_type_register_static_simple(G_TYPE_INTERFACE, "{name}", sizeof({struct}),\n'
                        f"            (GClassInitFunc) {low}__describe, 0, NULL, 0);\n" +
                        "".join(f"        if (!g_type_is_a(t, {n})) g_type_interface_add_prerequisite(t, {n});\n" for n in needs) +
                        "        g_once_init_leave(&type, t);\n    }\n    return type;\n}\n")
        if complete:
            self.calls(e, record, f"{low.upper()}_VTABLE")
            self.head.append(f"#define {low.upper()}_VTABLE(o) "
                             f"G_TYPE_INSTANCE_GET_INTERFACE((o), {low}_get_type(), {struct})")
        # The class has the value, so ask it.
        for p in [Property(p, self.space, e) for p in e.findall(CORE + "property")]:
            self.through_property(p, name)

    def through_property(self, p, name):
        g, s = p.get_method, p.set_method
        if g is not None and not params(g) and p.readable and p.kind.how != "gtype":
            r, f = type_of(g.find(CORE + "return-value")), g.get(CNS + "identifier")
            if r and f not in self.done:
                self.done.add(f)
                # Whoever asks doesn't get to keep it, but the object does.
                free = p.kind.free("v") if g.find(CORE + "return-value").get("transfer-ownership") == "none" else None
                if p.kind.how in ("string", "boxed"):
                    free = None
                keep = f"    {free};\n" if free else ""
                self.out.append(f"WEAK {r} {f}({name} *self) {{\n    {p.kind.c} v = 0;\n"
                                f'    g_object_get(self, "{p.name}", &v, NULL);\n{keep}    return ({r}) v;\n}}\n')
        if s is not None and len(params(s)) == 1 and p.writable:
            t, f = type_of(params(s)[0]), s.get(CNS + "identifier")
            if t and f not in self.done and type_of(s.find(CORE + "return-value")) == "void":
                self.done.add(f)
                self.out.append(f"WEAK void {f}({name} *self, {t} v) {{\n"
                                f'    g_object_set(self, "{p.name}", v, NULL);\n}}\n')

    def implemented(self, e):
        """Interfaces of a class that its parents don't have."""
        def names(e, s):
            for i in e.findall(CORE + "implements"):
                yield i.get("name") if "." in i.get("name") else f"{s.name}.{i.get('name')}"
        mine = list(names(e, self.space))
        p, s = parent_of(e, self.space)
        while p is not None:
            mine = [m for m in mine if m not in set(names(p, s))]
            p, s = parent_of(p, s)
        return [find(m, self.space) for m in mine]

    def klass(self, e):
        low, name = lower(e), ctype(e)
        big = low.upper()
        record, _ = find(e.get(GLIB + "type-struct"), self.space)
        struct = self.complete(e)
        parent, ps = parent_of(e, self.space)
        own_fields = e.findall(CORE + "field")
        if not own_fields:
            depth, up, us = 0, parent, ps
            while up is not None:
                depth, (up, us) = depth + 1, parent_of(up, us)
            self.structs.append((depth, f"struct _{name} {{ {ctype(parent)} parent_instance; }};"))
        props = [Property(p, self.space, e) for p in e.findall(CORE + "property")]
        interfaces = self.implemented(e)
        have = {p.name for p in props}
        up, us = parent, ps
        above = set()
        while up is not None:
            above |= {p.get("name") for p in up.findall(CORE + "property")}
            up, us = parent_of(up, us)
        for i, s in interfaces:
            if i is None or s.name in ("Gio",):
                continue
            for p in i.findall(CORE + "property"):
                if p.get("name") not in have and p.get("name") not in above:
                    have.add(p.get("name"))
                    q = Property(p, s, i, True)
                    # The interface's own functions go through g_object_set.
                    q.get_method = q.set_method = None
                    q.number = "P_" + big + "_" + q.field.upper().rstrip("_")
                    props.append(q)
        # The structure.
        self.head.append(f"#ifndef {big}_FIELDS\n#define {big}_FIELDS\n#endif")
        # A newer GTK can have a property that we already remember something under the name of. If both are the same
        # kind of number, that is the property's value.
        own = own_fields_of(big)
        for p in props:
            if p.field in own and not (p.kind.number and own[p.field] == p.kind.c.strip()):
                p.field += "_"
        fields = "".join(f"    {p.kind.c} {p.field};\n" for p in props if p.field not in own)
        self.head.append(f"typedef struct {{\n    char used;\n{fields}    {big}_FIELDS\n}} {name}Fields;")
        self.head.append(f"extern int {low}__fields;\n#define {big}_P(o) "
                         f"((({name}Fields *) G_STRUCT_MEMBER_P((o), {low}__fields)))")
        if props:
            self.head.append(f"enum {{ {', '.join([props[0].number + ' = 1'] + [p.number for p in props[1:]])} }};\n"
                             f"extern GParamSpec *{low}__props[{len(props) + 1}];")
        self.head += [f"void {low}__class_init({struct} *) HOOK;", f"void {low}__init({name} *) HOOK;",
                      f"void {low}__changed({name} *, int) HOOK;", f"void {low}__finalize({name} *) HOOK;"]
        self.out.append(f"int {low}__fields;\nstatic gpointer {low}__parent;")
        self.out.append(f"static void {low}__free(GObject *o) {{\n    {name}Fields *f = {big}_P(o);\n"
                        f"    if ({low}__finalize) {low}__finalize(({name} *) o);\n" +
                        "".join(f"    {p.kind.free('f->' + p.field)};\n" for p in props if p.kind.free("x")) +
                        f"    (void) f;\n    G_OBJECT_CLASS({low}__parent)->finalize(o);\n}}\n")
        if props:
            self.properties(e, low, name, big, props)
        # The class.
        self.out.append(f"static void {low}__describe({struct} *c) {{\n"
                        f"    {low}__parent = g_type_class_peek_parent(c);\n"
                        f"    g_type_class_adjust_private_offset(c, &{low}__fields);\n"
                        f"    G_OBJECT_CLASS(c)->finalize = {low}__free;")
        if props:
            self.out.append(f"    G_OBJECT_CLASS(c)->get_property = {low}__get;\n"
                            f"    G_OBJECT_CLASS(c)->set_property = {low}__set;")
            for p in props:
                if p.override:
                    self.out.append(f'    g_object_class_override_property(G_OBJECT_CLASS(c), {p.number}, "{p.name}");\n'
                                    f'    {low}__props[{p.number}] = '
                                    f'g_object_class_find_property(G_OBJECT_CLASS(c), "{p.name}");')
                else:
                    self.out.append(f"    g_object_class_install_property(G_OBJECT_CLASS(c), {p.number},\n"
                                    f"        {low}__props[{p.number}] = {p.spec()});")
        self.signals(e, record, struct)
        self.out.append(f"    if ({low}__class_init) {low}__class_init(c);\n}}\n")
        self.out.append(f"static void {low}__start({name} *o) {{\n    {name}Fields *f = {big}_P(o);\n    f->used = 1;")
        for p in props:
            v = p.kind.default(p.default) if p.kind.how != "gtype" else "G_TYPE_NONE"
            if v and not (p.kind.how in ("object", "boxed", "pointer", "variant", "expression")):
                self.out.append(f"    f->{p.field} = {v};")
        self.out.append(f"    if ({low}__init) {low}__init(o);\n}}\n")
        flags = ["G_TYPE_FLAG_ABSTRACT"] if e.get("abstract") == "1" else []
        flags += ["G_TYPE_FLAG_FINAL"] if e.get("final") == "1" or e.get(GLIB + "final") == "1" else []
        tables = ""
        for i, s in interfaces:
            if i is None:
                continue
            table, _ = find(i.get(GLIB + "type-struct"), s)
            t = ctype(table) if table is not None and table.findall(CORE + "field") else "GTypeInterface"
            hook = f"{low}__{re.sub('^(gtk|gdk|gsk|adw)_', '', lower(i))}"
            self.head.append(f"void {hook}({t} *) HOOK;")
            tables += (f"        static const GInterfaceInfo {lower(i)} = {{ (GInterfaceInitFunc) {hook}, NULL, NULL }};\n"
                       f"        g_type_add_interface_static(t, {lower(i)}_get_type(), &{lower(i)});\n")
        parent_type = parent.get(GLIB + "get-type")
        parent_type = "G_TYPE_OBJECT" if parent_type in ("intern", "g_object_get_type") else parent_type + "()"
        self.out.append(f"GType {low}_get_type(void) {{\n    static GType type;\n    if (g_once_init_enter(&type)) {{\n"
                        f'        GType t = g_type_register_static_simple({parent_type}, "{name}", sizeof({struct}),\n'
                        f"            (GClassInitFunc) {low}__describe, sizeof({name}), (GInstanceInitFunc) {low}__start, "
                        f"{' | '.join(flags) or 0});\n"
                        f"        {low}__fields = g_type_add_instance_private(t, sizeof({name}Fields));\n{tables}"
                        "        g_once_init_leave(&type, t);\n    }\n    return type;\n}\n")
        self.constructors(e, name, low, props)
        if record is not None and record.findall(CORE + "field"):
            self.head.append(f"#define {big}_VTABLE(o) G_TYPE_INSTANCE_GET_CLASS((o), {low}_get_type(), {struct})")
            self.calls(e, record, f"{big}_VTABLE")

    def properties(self, e, low, name, big, props):
        self.out.append(f"GParamSpec *{low}__props[{len(props) + 1}];")
        gets, sets = [], []
        for p in props:
            k, f = p.kind, f"{big}_P(self)->{p.field}"
            g, s = p.get_method, p.set_method
            getter = setter = None
            if g is not None and not params(g) and type_of(g.find(CORE + "return-value")) not in (None, "void"):
                getter, r = g.get(CNS + "identifier"), type_of(g.find(CORE + "return-value"))
                whole = g.find(CORE + "return-value").get("transfer-ownership") != "none"
                if getter not in self.done:
                    self.done.add(getter)
                    v = k.copy(f) if whole and not k.weak else f
                    self.out.append(f"WEAK {r} {getter}({name} *self) {{\n    return ({r}) {v};\n}}\n")
                if whole and not k.number:
                    # Asking for the property has to give back one reference only.
                    getter = None if k.weak else getter
            # Everything that sets it ends up here.
            self.head.append(f"gboolean {low}__put_{p.field}({name} *self, {k.c} v);")
            free = k.free("old")
            self.out.append(f"gboolean {low}__put_{p.field}({name} *self, {k.c} v) {{\n"
                            f"    {k.c} old = {f};\n    if ({k.same('old', 'v')}) return FALSE;\n"
                            f"    {f} = {k.copy('v')};\n" +
                            (f"    kg_child_changed((GtkWidget *) self, old, v);\n" if p.name in CHILDREN and
                             name not in INDIRECT and k.c == "GtkWidget *" and is_a(e, self.space, "GtkWidget") else "") +
                            (f"    {free};\n" if free else "") +
                            f"    if ({low}__changed) {low}__changed(self, {p.number});\n"
                            f"    g_object_notify_by_pspec(G_OBJECT(self), {low}__props[{p.number}]);\n"
                            "    return TRUE;\n}\n")
            if s is not None and len(params(s)) == 1 and type_of(params(s)[0]) and \
                    type_of(s.find(CORE + "return-value")) == "void":
                setter, t = s.get(CNS + "identifier"), type_of(params(s)[0])
                if setter not in self.done:
                    self.done.add(setter)
                    give = params(s)[0].get("transfer-ownership") == "full" and k.free("v")
                    self.out.append(f"WEAK void {setter}({name} *self, {t} v) {{\n"
                                    f"    {low}__put_{p.field}(self, ({k.c}) v);\n" +
                                    (f"    {k.free('v')};\n" if give else "") + "}\n")
                    setter = None if give else setter
                elif params(s)[0].get("transfer-ownership") == "full":
                    setter = None
            if name != "GtkText" and p.name in EDITABLE and is_a(e, self.space, "GtkWidget") and \
                    any(i.get("name") == "Editable" for i in e.findall(CORE + "implements")):
                # The text in it has these.
                gets.append(f"    case {p.number}: kg_editable_property(o, \"{p.name}\", v, NULL); break;")
                if p.writable:
                    sets.append(f"    case {p.number}: kg_editable_property(o, \"{p.name}\", NULL, v); break;")
                continue
            if p.readable:
                whole = g is not None and g.find(CORE + "return-value").get("transfer-ownership") != "none"
                verb = "take" if getter and whole and not k.number else "set"
                gets.append(f"    case {p.number}: {k.value(verb)}(v, (gpointer) {getter + '(self)' if getter else f}); break;"
                            if not k.number else
                            f"    case {p.number}: {k.value('set')}(v, {getter + '(self)' if getter else f}); break;")
            if p.writable:
                c = "" if k.number else "(gpointer) "
                sets.append(f"    case {p.number}: {setter or low + '__put_' + p.field}(self, {c}{k.value('get')}(v)); break;")
        for verb, const, cases in (("get", "", gets), ("set", "const ", sets)):
            self.out.append(f"static void {low}__{verb}(GObject *o, guint id, {const}GValue *v, GParamSpec *s) {{\n"
                            f"    {name} *self = ({name} *) o;\n    (void) self;\n    switch (id) {{\n" + "\n".join(cases) +
                            "\n    default: G_OBJECT_WARN_INVALID_PROPERTY_ID(o, id, s);\n    }\n}\n")

    def constructors(self, e, name, low, props):
        by_name = {p.field: p for p in props}
        up, s = parent_of(e, self.space)
        while up is not None:
            for p in up.findall(CORE + "property"):
                q = Property(p, s, up)
                by_name.setdefault(q.field, q)
            up, s = parent_of(up, s)
        for m in e.findall(CORE + "constructor"):
            f, r = m.get(CNS + "identifier"), type_of(m.find(CORE + "return-value"))
            args, text, after = [], "", ""
            if m.get("throws") == "1" or not (m.get("name") == "new" or m.get("name").startswith("new_with_")):
                continue
            for a in params(m):
                p, t = by_name.get(a.get("name")), type_of(a)
                if p is None or t is None or not p.writable or p.kind.number == t.endswith("*"):
                    break
                args.append(f"{t} {a.get('name')}")
                text += f', "{p.name}", {a.get("name")}'
                if a.get("transfer-ownership") == "full" and p.kind.free("x"):
                    after += f"    {p.kind.free(a.get('name'))};\n"
            else:
                if r and f not in self.done:
                    self.done.add(f)
                    self.out.append(f"WEAK {r} {f}({', '.join(args) or 'void'}) {{\n"
                                    f"    gpointer o = g_object_new({low}_get_type(){text}, NULL);\n{after}    return o;\n}}\n")

    def run(self):
        out = []
        for e in self.space.root:
            self.out = []
            kind = tag(e)
            if kind in ("enumeration", "bitfield"):
                self.enumeration(e)
            elif kind == "record" and e.get(GLIB + "get-type"):
                self.boxed(e)
            elif kind == "interface":
                self.interface(e)
            elif kind == "class" and e.get(GLIB + "fundamental") != "1" and \
                    not any(is_a(e, self.space, o) for o in OWN_KIND):
                self.klass(e)
            out.append("\n".join(self.out))
        low = self.space.name.lower()
        with open(f"{self.folder}/{low}-fields.h", "w") as f:
            f.write("/* Made by generate.py. */\n#pragma once\n" +
                    "\n".join([s for _, s in sorted(self.structs)] + self.head) + "\n")
        size = sum(map(len, out)) / self.parts
        part, room = 0, 0
        files = [open(f"{self.folder}/{low}-{i}.c", "w") for i in range(self.parts)]
        for f in files:
            f.write("/* Made by generate.py. */\n" + self.includes)
        for text in out:
            files[part].write(text + "\n")
            room += len(text)
            if room > size * (part + 1) and part + 1 < self.parts:
                part += 1
        for f in files:
            f.close()


if __name__ == "__main__":
    space, folder, parts = sys.argv[1:]
    os.makedirs(folder, exist_ok=True)
    Writer(Space.get(space), folder, int(parts)).run()
