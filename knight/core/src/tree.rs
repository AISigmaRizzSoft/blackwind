// SPDX-License-Identifier: MIT
//! The widget tree and the interface for building it.
use crate::css::{Element, Problem, States};
use crate::driven::{Drawing, Lines, Span};
use crate::input::Action;
use crate::style::{Origin, Style, Styles};
use crate::text::Fonts;
use cosmic_text::Buffer;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Names a widget. Stays valid until the widget is removed, and is never
/// reused after that.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Id {
    pub(crate) index: u32,
    pub(crate) age: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// Smaller by this much at the top, right, bottom and left.
    pub fn shrink(&self, [t, r, b, l]: [f32; 4]) -> Rect {
        Rect { x: self.x + l, y: self.y + t, w: (self.w - l - r).max(0.0), h: (self.h - t - b).max(0.0) }
    }

    /// The smallest one around both.
    pub fn around(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        let (r, b) = ((self.x + self.w).max(o.x + o.w), (self.y + self.h).max(o.y + o.h));
        Rect { x, y, w: r - x, h: b - y }
    }

    pub fn overlap(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = ((self.x + self.w).min(o.x + o.w), (self.y + self.h).min(o.y + o.h));
        Rect { x, y, w: (r - x).max(0.0), h: (b - y).max(0.0) }
    }
}

impl Id {
    /// For other languages. Never 0.
    pub fn number(self) -> u64 {
        (self.age as u64) << 32 | (self.index as u64 + 1)
    }

    pub fn from_number(n: u64) -> Option<Id> {
        Some(Id { index: (n as u32).checked_sub(1)?, age: (n >> 32) as u32 })
    }
}

/// What to do with space a widget doesn't need.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Align {
    #[default]
    Fill,
    Start,
    Center,
    End,
}

/// What pressing a button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    Click,
    /// Stays down until pressed again.
    Toggle,
    /// Like toggle, but lets go of the others with the same parent.
    Radio,
}

/// The text being edited in an entry.
#[derive(Default)]
pub(crate) struct Field {
    pub text: String,
    pub placeholder: String,
    /// Byte positions. The selection is between the two.
    pub cursor: usize,
    pub anchor: usize,
    /// Text an input method is still working on, and the cursor in it.
    pub preedit: (String, usize),
    /// How far the text is moved left to keep the cursor in view.
    pub scroll: f32,
    /// What to show for each character of a password.
    pub hidden: Option<char>,
}

/// Pixels from the top left, 0xAARRGGBB with colors premultiplied. Copies share
/// them.
#[derive(Clone, PartialEq)]
pub struct Image {
    pub(crate) width: usize,
    pub(crate) pixels: Rc<Vec<u32>>,
}

impl Image {
    /// None if the number of pixels doesn't fit.
    pub fn new(width: usize, height: usize, pixels: Vec<u32>) -> Option<Image> {
        let good = width > 0 && height > 0 && width.checked_mul(height) == Some(pixels.len());
        good.then(|| Image { width, pixels: Rc::new(pixels) })
    }

    /// 0xAARRGGBB, premultiplied, row by row.
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }

    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.pixels.len() / self.width
    }

    /// The same, enlarged or shrunk to cover this many pixels exactly. Drawing
    /// one that has the right size already is much faster.
    pub fn covering(&self, width: usize, height: usize) -> Image {
        let (width, height) = (width.max(1), height.max(1));
        let mut pixels = vec![0; width * height];
        let area = Rect { x: 0.0, y: 0.0, w: width as f32, h: height as f32 };
        crate::paint::draw_covering(&mut pixels, width, area, self);
        Image { width, pixels: Rc::new(pixels) }
    }
}

pub(crate) enum Kind {
    Box {
        vertical: bool,
        spacing: f32,
    },
    /// `cut` puts an ellipsis where there is no room.
    Label {
        text: String,
        wrap: bool,
        cut: bool,
        /// For toolkits, which say more. See [`crate::driven`].
        lines: Option<Lines>,
        spans: Vec<Span>,
    },
    Image {
        image: Image,
        size: (f32, f32),
    },
    Button {
        press: Press,
        on: bool,
    },
    Switch {
        on: bool,
    },
    Slider {
        min: f64,
        max: f64,
        step: f64,
        value: f64,
    },
    Entry(Field),
    Scroll {
        offset: f32,
        content: f32,
    },
}

impl Kind {
    fn label(text: &str, wrap: bool, cut: bool) -> Kind {
        Kind::Label { text: text.into(), wrap, cut, lines: None, spans: vec![] }
    }
}

pub(crate) struct Node {
    pub parent: Option<Id>,
    pub children: Vec<Id>,
    pub kind: Kind,
    pub name: String,
    pub css_id: String,
    pub backdrop: Option<Image>,
    pub max_width: f32,
    pub classes: Vec<String>,
    pub states: States,
    pub visible: bool,
    pub draggable: bool,
    pub expand: (bool, bool),
    pub align: (Align, Align),
    /// Name for assistive technology, if the content doesn't provide one.
    pub label: Option<String>,
    pub style: Rc<Style>,
    /// Styles of parts that are not widgets of their own.
    pub parts: Vec<(&'static str, Rc<Style>)>,
    /// The border box, in the window.
    pub rect: Rect,
    /// Where a toolkit put it, counted from its parent.
    pub local: Rect,
    pub clip: bool,
    /// Something else draws a picture of it.
    pub elsewhere: bool,
    pub fade: f32,
    pub below: Vec<Drawing>,
    pub above: Vec<Drawing>,
    /// The style sheets that its tree was styled with, for the outermost widget.
    pub age: u32,
    /// Whether its style, and all in it, has to be found again; and whether it
    /// is in the list of those.
    pub stale: bool,
    pub listed: bool,
    /// Laid out text, and the width it was laid out for.
    pub lines: Option<(Option<f32>, Buffer)>,
    pub widths: Option<(f32, f32)>,
}

impl Node {
    pub fn part(&self, name: &str) -> &Rc<Style> {
        self.parts.iter().find(|(n, _)| *n == name).map_or(&self.style, |(_, s)| s)
    }

    pub fn enabled(&self) -> bool {
        !self.states.has(States::DISABLED)
    }

    /// The box inside border and padding.
    pub fn content(&self) -> Rect {
        let (b, p) = (self.style.border.0, self.style.padding.0);
        self.rect.shrink(std::array::from_fn(|i| b[i] + p[i]))
    }
}

/// What finds pictures by their name, and those that it found.
pub(crate) type Pictures = (Option<Box<dyn Fn(&str) -> Option<Image>>>, RefCell<HashMap<String, Option<Image>>>);

pub struct Ui {
    nodes: Vec<(u32, Option<Node>)>,
    free: Vec<u32>,
    root: Id,
    pub(crate) styles: Styles,
    pub(crate) fonts: Fonts,
    pub(crate) pictures: Pictures,
    pub(crate) focus: Option<Id>,
    pub(crate) hover: Option<Id>,
    /// The widget the mouse button went down on.
    pub(crate) grab: Option<Id>,
    /// Where it went down on a draggable widget, and whether that is being
    /// dragged by now.
    pub(crate) drag: Option<(f32, f32, bool)>,
    pub(crate) pointer: (f32, f32),
    /// Show where the focus is, because the keyboard was used last.
    pub(crate) show_focus: bool,
    pub(crate) actions: Vec<Action>,
    pub(crate) size: (f32, f32),
    /// Widgets whose style, or that of what is in them, may be different now.
    stale: Vec<Id>,
    /// What outermost widgets inherit.
    pub(crate) first: Rc<Style>,
    /// Goes up with every new style sheet.
    age: u32,
    pub(crate) relayout: bool,
    pub(crate) redraw: bool,
}

/// Names of the parts of each kind, outermost first.
fn parts_of(kind: &Kind) -> &'static [&'static str] {
    match kind {
        Kind::Switch { .. } => &["slider"],
        Kind::Slider { .. } => &["trough", "highlight", "slider"],
        Kind::Entry(_) => &["selection", "placeholder"],
        _ => &[],
    }
}

impl Ui {
    /// A window with a vertical box in it.
    pub fn new(fonts: Fonts, title: &str) -> Ui {
        let mut ui = Ui {
            nodes: vec![],
            free: vec![],
            root: Id { index: 0, age: 0 },
            styles: Styles::default(),
            fonts,
            pictures: Default::default(),
            focus: None,
            hover: None,
            grab: None,
            drag: None,
            pointer: (0.0, 0.0),
            show_focus: false,
            actions: vec![],
            size: (0.0, 0.0),
            stale: vec![],
            first: Rc::default(),
            age: 1,
            relayout: true,
            redraw: true,
        };
        let problems = ui.set_css(Origin::Base, crate::BASE_THEME);
        debug_assert!(problems.is_empty(), "{problems:?}");
        ui.root = ui.create("window", Kind::Box { vertical: true, spacing: 0.0 });
        ui.set_label(ui.root, title);
        ui
    }

    pub fn root(&self) -> Id {
        self.root
    }

    fn create(&mut self, name: &str, kind: Kind) -> Id {
        let node = Node {
            parent: None,
            children: vec![],
            kind,
            name: name.into(),
            css_id: String::new(),
            backdrop: None,
            max_width: f32::INFINITY,
            classes: vec![],
            states: States::default(),
            visible: true,
            draggable: false,
            expand: (false, false),
            align: Default::default(),
            label: None,
            style: Rc::default(),
            parts: vec![],
            rect: Rect::default(),
            local: Rect::default(),
            clip: false,
            elsewhere: false,
            fade: 1.0,
            below: vec![],
            above: vec![],
            age: 0,
            stale: false,
            listed: false,
            lines: None,
            widths: None,
        };
        if let Some(index) = self.free.pop() {
            let slot = &mut self.nodes[index as usize];
            slot.1 = Some(node);
            return Id { index, age: slot.0 };
        }
        self.nodes.push((0, Some(node)));
        Id { index: self.nodes.len() as u32 - 1, age: 0 }
    }

    pub fn exists(&self, id: Id) -> bool {
        self.nodes.get(id.index as usize).is_some_and(|(age, n)| *age == id.age && n.is_some())
    }

    /// Panics if the widget was removed, like indexing a list out of bounds.
    pub(crate) fn node(&self, id: Id) -> &Node {
        assert!(self.exists(id), "widget was removed");
        self.nodes[id.index as usize].1.as_ref().unwrap()
    }

    pub(crate) fn node_mut(&mut self, id: Id) -> &mut Node {
        assert!(self.exists(id), "widget was removed");
        self.nodes[id.index as usize].1.as_mut().unwrap()
    }

    // Creating widgets. They appear once added to something.

    pub fn row(&mut self, spacing: f32) -> Id {
        self.create("box", Kind::Box { vertical: false, spacing })
    }

    pub fn column(&mut self, spacing: f32) -> Id {
        self.create("box", Kind::Box { vertical: true, spacing })
    }

    /// Text that stays on one line.
    pub fn text(&mut self, text: &str) -> Id {
        self.create("label", Kind::label(text, false, false))
    }

    /// Text that may take several lines.
    pub fn paragraph(&mut self, text: &str) -> Id {
        self.create("label", Kind::label(text, true, false))
    }

    /// Text on one line that ends in an ellipsis if there is too little room.
    pub fn short_text(&mut self, text: &str) -> Id {
        self.create("label", Kind::label(text, false, true))
    }

    /// A picture that takes this much space. It keeps its shape and is centered.
    pub fn image(&mut self, image: Image, width: f32, height: f32) -> Id {
        self.create("image", Kind::Image { image, size: (width, height) })
    }

    /// A button with nothing in it.
    pub fn empty_button(&mut self, press: Press) -> Id {
        self.create("button", Kind::Button { press, on: false })
    }

    pub fn button(&mut self, text: &str) -> Id {
        let b = self.empty_button(Press::Click);
        let label = self.text(text);
        self.set_align(label, Align::Center, Align::Center);
        self.set_expand(label, true, false);
        self.add(b, label);
        b
    }

    pub fn switch(&mut self, on: bool) -> Id {
        let s = self.create("switch", Kind::Switch { on });
        self.node_mut(s).states.set(States::CHECKED, on);
        self.set_align(s, Align::Fill, Align::Center);
        s
    }

    pub fn slider(&mut self, min: f64, max: f64, step: f64, value: f64) -> Id {
        assert!(min < max && step > 0.0, "slider needs a range");
        let value = value.clamp(min, max);
        self.create("scale", Kind::Slider { min, max, step, value })
    }

    pub fn entry(&mut self, text: &str, placeholder: &str) -> Id {
        let field = Field { placeholder: placeholder.into(), ..Default::default() };
        let e = self.create("entry", Kind::Entry(field));
        self.set_text(e, text);
        e
    }

    /// Shows its child, and scrolls when that is too tall.
    pub fn scroll(&mut self) -> Id {
        self.create("scrolledwindow", Kind::Scroll { offset: 0.0, content: 0.0 })
    }

    // Changing the tree.

    pub fn add(&mut self, parent: Id, child: Id) {
        self.add_at(parent, child, usize::MAX);
    }

    /// Like `add`, but before the widget that is at this place now.
    pub fn add_at(&mut self, parent: Id, child: Id, at: usize) {
        assert!(self.node(child).parent.is_none(), "widget already has a parent");
        assert!(!self.ancestors(parent).contains(&child), "widget can't contain itself");
        let children = &mut self.node_mut(parent).children;
        children.insert(at.min(children.len()), child);
        self.relayout = true;
        self.node_mut(child).parent = Some(parent);
        self.mark(parent);
    }

    /// Remove a widget and everything in it.
    pub fn remove(&mut self, id: Id) {
        assert!(id != self.root, "the window can't be removed");
        if let Some(p) = self.node(id).parent {
            self.node_mut(p).children.retain(|c| *c != id);
            self.relayout = true;
            self.mark(p);
        }
        let mut list = vec![id];
        while let Some(id) = list.pop() {
            let slot = &mut self.nodes[id.index as usize];
            list.extend(slot.1.take().unwrap().children);
            slot.0 += 1;
            self.free.push(id.index);
            for gone in [&mut self.focus, &mut self.hover, &mut self.grab] {
                gone.take_if(|g| *g == id);
            }
        }
    }

    /// Remove everything in a widget.
    pub fn clear(&mut self, id: Id) {
        self.node(id).children.clone().into_iter().for_each(|c| self.remove(c));
    }

    /// The widget itself, its parent, and so on up to the root.
    pub(crate) fn ancestors(&self, id: Id) -> Vec<Id> {
        std::iter::successors(Some(id), |id| self.node(*id).parent).collect()
    }

    // Properties.

    pub fn set_css_id(&mut self, id: Id, name: &str) {
        self.node_mut(id).css_id = name.into();
        self.mark(id);
    }

    pub fn set_class(&mut self, id: Id, class: &str, on: bool) {
        let classes = &mut self.node_mut(id).classes;
        if classes.iter().any(|c| c == class) != on {
            classes.retain(|c| c != class);
            if on {
                classes.push(class.into());
            }
            self.mark(id);
        }
    }

    /// A picture behind a widget's content, large enough to cover all of it.
    pub fn set_backdrop(&mut self, id: Id, image: Option<Image>) {
        self.node_mut(id).backdrop = image;
        self.redraw = true;
    }

    /// Never ask for more than this, on top of what the style says.
    pub fn set_max_width(&mut self, id: Id, width: f32) {
        self.node_mut(id).max_width = width;
        self.relayout = true;
    }

    pub fn set_expand(&mut self, id: Id, horizontal: bool, vertical: bool) {
        self.node_mut(id).expand = (horizontal, vertical);
        self.relayout = true;
    }

    pub fn set_align(&mut self, id: Id, horizontal: Align, vertical: Align) {
        self.node_mut(id).align = (horizontal, vertical);
        self.relayout = true;
    }

    pub fn set_visible(&mut self, id: Id, on: bool) {
        self.node_mut(id).visible = on;
        // Others may be the first or last one now.
        self.mark(self.node(id).parent.unwrap_or(id));
        (self.relayout, self.redraw) = (true, true);
        if !on {
            self.forget_hidden();
        }
    }

    /// Let the user drag a widget. It reports [`Action::Drag`] and then
    /// [`Action::Drop`], or [`Action::Clicked`] if it wasn't moved. Controls in
    /// it can't be used meanwhile.
    pub fn set_draggable(&mut self, id: Id, on: bool) {
        self.node_mut(id).draggable = on;
    }

    pub fn set_enabled(&mut self, id: Id, on: bool) {
        self.set_state(id, States::DISABLED, !on);
        if !on {
            self.forget_hidden();
        }
    }

    /// Take focus and pointer away from widgets that can't have them any more.
    fn forget_hidden(&mut self) {
        if self.focus.is_some_and(|f| !self.shows(f)) {
            self.focus(None);
        }
        if self.grab.is_some_and(|g| !self.shows(g)) {
            self.grab = None;
        }
    }

    /// Name for assistive technology. For the window this is its title.
    pub fn set_label(&mut self, id: Id, label: &str) {
        self.node_mut(id).label = Some(label.into());
    }

    pub fn set_text(&mut self, id: Id, new: &str) {
        let node = self.node_mut(id);
        match &mut node.kind {
            Kind::Label { text, .. } => *text = new.into(),
            Kind::Entry(f) => {
                let new = crate::input::one_line(new);
                *f = Field {
                    cursor: new.len(),
                    anchor: new.len(),
                    text: new,
                    placeholder: std::mem::take(&mut f.placeholder),
                    hidden: f.hidden,
                    ..Default::default()
                }
            }
            _ => panic!("widget has no text"),
        }
        self.text_changed(id);
    }

    pub(crate) fn text_changed(&mut self, id: Id) {
        let node = self.node_mut(id);
        (node.lines, node.widths) = (None, None);
        self.relayout = true;
    }

    /// Text of a label or entry.
    pub fn text_of(&self, id: Id) -> &str {
        match &self.node(id).kind {
            Kind::Label { text, .. } => text,
            Kind::Entry(f) => &f.text,
            _ => "",
        }
    }

    pub fn is_on(&self, id: Id) -> bool {
        matches!(self.node(id).kind, Kind::Switch { on: true } | Kind::Button { on: true, .. })
    }

    /// Turn a switch or toggle on or off.
    pub fn set_on(&mut self, id: Id, new: bool) {
        let node = self.node_mut(id);
        let mut radio = false;
        match &mut node.kind {
            Kind::Switch { on } => *on = new,
            Kind::Button { on, press } => {
                *on = new;
                radio = *press == Press::Radio;
            }
            _ => panic!("widget can't be on or off"),
        }
        self.set_state(id, States::CHECKED, new);
        if radio && new {
            for other in self.radio_group(id).into_iter().filter(|o| *o != id && self.is_on(*o)).collect::<Vec<_>>() {
                self.set_on(other, false);
            }
        }
    }

    pub(crate) fn radio_group(&self, id: Id) -> Vec<Id> {
        let Some(parent) = self.node(id).parent else { return vec![id] };
        let radio = |c: &Id| matches!(self.node(*c).kind, Kind::Button { press: Press::Radio, .. });
        self.node(parent).children.iter().copied().filter(radio).collect()
    }

    /// Value of a slider.
    pub fn value(&self, id: Id) -> f64 {
        match self.node(id).kind {
            Kind::Slider { value, .. } => value,
            _ => 0.0,
        }
    }

    /// Set a slider to the nearest step. Returns whether that changed it.
    pub fn set_value(&mut self, id: Id, to: f64) -> bool {
        let Kind::Slider { min, max, step, value } = &mut self.node_mut(id).kind else { return false };
        let to = if to.is_finite() { to } else { *min };
        let to = (*min + ((to - *min) / *step).round() * *step).clamp(*min, *max);
        let changed = to != *value;
        *value = to;
        self.redraw |= changed;
        changed
    }

    /// Where a widget is, without its margin. Up to date after `layout`.
    pub fn rect(&self, id: Id) -> Rect {
        self.node(id).rect
    }

    // Styling.

    /// Replace the style sheet of one origin. Returns what was wrong with it;
    /// the rest of it applies.
    pub fn set_css(&mut self, origin: Origin, css: &str) -> Vec<Problem> {
        self.age += 1;
        self.styles.set(origin, css)
    }

    /// Lines are as high as their font asks for, unless a style sheet says more.
    pub fn use_font_lines(&mut self) {
        self.first = Rc::new(Style { line_height: crate::style::NORMAL, ..Style::default() });
        self.age += 1;
    }

    /// What a name from `@define-color` stands for.
    pub fn named_color(&self, name: &str) -> Option<crate::style::Color> {
        self.styles.named_color(name)
    }

    /// Values that made no sense, found while styling.
    pub fn take_css_problems(&mut self) -> Vec<Problem> {
        std::mem::take(&mut self.styles.problems)
    }

    pub(crate) fn set_state(&mut self, id: Id, state: States, on: bool) {
        let states = &mut self.node_mut(id).states;
        if states.has(state) != on {
            states.set(state, on);
            self.mark(id);
        }
    }

    /// A widget looks different, or something is new or gone in it.
    pub(crate) fn mark(&mut self, id: Id) {
        let n = self.node_mut(id);
        n.stale = true;
        if !std::mem::replace(&mut n.listed, true) {
            self.stale.push(id);
        }
    }

    pub(crate) fn has_stale(&self) -> bool {
        self.stale.iter().any(|id| self.exists(*id) && self.node(*id).stale)
    }

    pub(crate) fn update_styles(&mut self) {
        self.update_tree(self.root);
    }

    /// Bring the styles of everything in an outermost widget up to date.
    pub(crate) fn update_tree(&mut self, top: Id) {
        if self.node(top).age != self.age {
            self.node_mut(top).age = self.age;
            self.mark(top);
        }
        if self.stale.is_empty() {
            return;
        }
        let mut list = std::mem::take(&mut self.stale);
        // Some were styled with something else in the meantime.
        list.retain(|id| {
            let n = self.nodes.get_mut(id.index as usize).filter(|(age, _)| *age == id.age);
            n.and_then(|(_, n)| n.as_mut()).is_some_and(|n| {
                n.listed = n.stale;
                n.stale
            })
        });
        list.sort_unstable();
        // Those in other trees have to wait, and what is in another one that has
        // to be done is done with it.
        let (mut ways, mut waiting) = (vec![], vec![]);
        for id in list.iter().copied() {
            let way = self.ancestors(id);
            if way.last() != Some(&top) {
                waiting.push(id);
                continue;
            }
            self.node_mut(id).listed = false;
            if !way[1..].iter().any(|a| list.binary_search(a).is_ok() || !self.node(*a).visible) {
                ways.push(way);
            }
        }
        self.stale = waiting;
        ways.into_iter().for_each(|way| self.restyle(way));
    }

    /// Bring one widget's style up to date, and that of all around it if that
    /// is what it depends on. Other parts of the tree can wait.
    pub(crate) fn update_one(&mut self, id: Id) {
        let way = self.ancestors(id);
        let top = *way.last().unwrap();
        if self.node(top).age != self.age {
            self.node_mut(top).age = self.age;
            self.mark(top);
        }
        if let Some(at) = way.iter().rposition(|n| self.node(*n).stale) {
            self.restyle(way[at..].to_vec());
        }
    }

    /// Style a widget, given with all it is in, and everything in it.
    fn restyle(&mut self, way: Vec<Id>) {
        self.redraw = true;
        let shown = |c: &&Id| self.node(**c).visible;
        let place = |id: Id| match self.node(id).parent {
            None => (id, 0, 1),
            Some(p) => {
                let list: Vec<Id> = self.node(p).children.iter().filter(shown).copied().collect();
                (id, list.iter().position(|c| *c == id).unwrap_or(0), list.len())
            }
        };
        let mut path: Vec<_> = way.iter().rev().map(|id| place(*id)).collect();
        let above = way.get(1).map(|p| self.node(*p).style.clone()).unwrap_or_else(|| self.first.clone());
        self.style_node(&mut path, &above);
    }

    /// Style the last node in the path, then everything in it.
    fn style_node(&mut self, path: &mut Vec<(Id, usize, usize)>, parent: &Rc<Style>) {
        let id = path.last().unwrap().0;
        let elements: Vec<Element> = path
            .iter()
            .map(|(id, index, count)| {
                let n = self.nodes[id.index as usize].1.as_ref().unwrap();
                let (index, count) = (*index, *count);
                Element { name: &n.name, id: &n.css_id, classes: &n.classes, states: n.states, index, count }
            })
            .collect();
        let style = self.styles.style(&elements, parent);
        // Parts are inside one another, except for a slider's handle.
        let mut parts: Vec<(&'static str, Rc<Style>)> = vec![];
        let mut elements = elements;
        let states = elements.last().unwrap().states;
        for part in parts_of(&self.nodes[id.index as usize].1.as_ref().unwrap().kind) {
            elements.push(Element { name: part, id: "", classes: &[], states, index: 0, count: 1 });
            parts.push((part, self.styles.style(&elements, &style)));
            elements.pop();
        }
        let node = self.node_mut(id);
        node.stale = false;
        let changed = *node.style != *style || node.parts != parts;
        if changed {
            (node.lines, node.widths) = (None, None);
            node.style = style.clone();
            node.parts = parts;
            self.relayout = true;
        }
        let children = self.node(id).children.clone();
        let shown: Vec<Id> = children.into_iter().filter(|c| self.node(*c).visible).collect();
        self.relayout |= shown.is_empty();
        let count = shown.len();
        for (i, child) in shown.into_iter().enumerate() {
            path.push((child, i, count));
            self.style_node(path, &style);
            path.pop();
        }
    }
}
