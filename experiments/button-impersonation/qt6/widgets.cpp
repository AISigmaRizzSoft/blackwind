// SPDX-License-Identifier: LGPL-3.0-only OR GPL-2.0-only OR GPL-3.0-only
// The part of QtWidgets that a one-button app touches, on top of the engine.
// Written against Qt's public headers. Virtuals, sizes and moc data come from
// compiling those headers; our own state lives in side tables.
#include <QApplication>
#include <QCloseEvent>
#include <QLabel>
#include <QPushButton>
#include <QSocketNotifier>
#include <QVBoxLayout>
#include <unordered_map>
#include "../engine/knight.h"

namespace {
struct State { KnNode *node; KnWindow *window; QString title; };
std::unordered_map<const QWidget *, State> widgets;
struct LayoutState { KnNode *node; QMargins margins; int spacing; };
std::unordered_map<const QLayout *, LayoutState> layouts;

KnNode *node(const QWidget *w) { return widgets.at(w).node; }
void become(QWidget *w, int kind) {
    kn_node_free(node(w));
    widgets[w].node = kn_node_new(kind, w);
}
QSize measure(const QWidget *w) {
    // Drop the previous hint, or it would feed back into the natural size.
    int x, y;
    kn_set_min_size(node(w), 0, 0);
    kn_measure(node(w), &x, &y);
    return {x, y};
}

void pump() {
    auto applyHints = [] { // the app may override sizeHint()
        for (auto &[w, s] : widgets)
            if (!w->isWindow()) {
                QSize h = w->sizeHint();
                kn_set_min_size(s.node, h.width(), h.height());
            }
    };
    KnEvent e;
    do {
        while (kn_next_event(&e)) {
            auto *w = static_cast<QWidget *>(e.owner);
            if (e.type == KN_CLICK)
                static_cast<QAbstractButton *>(w)->click();
            else if (e.type == KN_CLOSE)
                w->close();
            applyHints();
        }
    } while (kn_update());
}
} // namespace

// ---- QApplication ----

QApplication::QApplication(int &argc, char **argv, int flags) : QGuiApplication(argc, argv, flags) {}
QApplication::~QApplication() {}
// QtCore does not deliver events to widgets; that is this library's job.
// Not implemented: event filters and passing ignored events to the parent.
bool QApplication::notify(QObject *o, QEvent *e) {
    return o->isWidgetType() ? o->event(e) : QGuiApplication::notify(o, e);
}
bool QApplication::event(QEvent *e) { return QGuiApplication::event(e); }
int QApplication::exec() { return QGuiApplication::exec(); }

// ---- QWidget ----

QWidget::QWidget(QWidget *parent, Qt::WindowFlags f) : QObject(nullptr) {
    // Inline functions compiled into apps read this struct directly.
    data = new QWidgetData();
    data->window_flags = f | (parent ? Qt::Widget : Qt::Window);
    d_ptr->isWidget = true;
    widgets[this] = {kn_node_new(KN_BOX, this), nullptr, {}};
    if (parent) setParent(parent);
}
QWidget::~QWidget() {
    kn_window_free(widgets[this].window);
    kn_node_free(node(this));
    widgets.erase(this);
    delete data;
}
void QWidget::setParent(QWidget *p) {
    data->window_flags &= ~Qt::Window;
    QObject::setParent(p);
}
bool QWidget::event(QEvent *e) {
    if (e->type() == QEvent::Close) {
        closeEvent(static_cast<QCloseEvent *>(e));
        return true;
    }
    return QObject::event(e);
}
void QWidget::closeEvent(QCloseEvent *e) { e->accept(); }
QSize QWidget::sizeHint() const { return measure(this); }
void QWidget::setWindowTitle(const QString &t) { widgets[this].title = t; }
void QWidget::show() { setVisible(true); }
void QWidget::setVisible(bool on) {
    State &s = widgets[this];
    if (!isWindow() || on == (s.window != nullptr)) return;
    if (!on) {
        kn_window_free(s.window);
        s.window = nullptr;
        return;
    }
    for (auto &[w, c] : widgets)
        if (w != this) {
            QSize h = w->sizeHint();
            kn_set_min_size(c.node, h.width(), h.height());
        }
    s.window = kn_window_new(s.node, s.title.toUtf8().constData());
    static auto *watch = new QSocketNotifier(kn_fd(), QSocketNotifier::Read, qApp);
    static bool once = (QObject::connect(watch, &QSocketNotifier::activated, qApp, [] { pump(); }), true);
    (void)once;
    pump();
}
bool QWidget::close() {
    QCloseEvent e;
    QCoreApplication::sendEvent(this, &e);
    if (!e.isAccepted()) return false;
    setVisible(false);
    for (auto &[w, s] : widgets)
        if (s.window) return true;
    QCoreApplication::quit(); // last window closed
    return true;
}

// ---- QLabel, QPushButton ----
// QFrame and QAbstractButton also have hidden constructors taking private
// data; the public ones are enough here.

QFrame::QFrame(QWidget *parent, Qt::WindowFlags f) : QWidget(parent, f) {}
QFrame::~QFrame() {}
bool QFrame::event(QEvent *e) { return QWidget::event(e); }

QLabel::QLabel(const QString &t, QWidget *parent, Qt::WindowFlags f) : QFrame(parent, f) {
    become(this, KN_LABEL);
    setText(t);
}
QLabel::~QLabel() {}
bool QLabel::event(QEvent *e) { return QFrame::event(e); }
void QLabel::setText(const QString &t) { kn_set_text(node(this), t.toUtf8().constData()); }
void QLabel::setAlignment(Qt::Alignment) {} // the engine always centres
QSize QLabel::sizeHint() const { return measure(this); }

QAbstractButton::QAbstractButton(QWidget *parent) : QWidget(parent) { become(this, KN_BUTTON); }
QAbstractButton::~QAbstractButton() {}
bool QAbstractButton::event(QEvent *e) { return QWidget::event(e); }
void QAbstractButton::setText(const QString &t) { kn_set_text(node(this), t.toUtf8().constData()); }
void QAbstractButton::nextCheckState() {}
void QAbstractButton::click() {
    nextCheckState();
    emit clicked(false);
}

QPushButton::QPushButton(const QString &t, QWidget *parent) : QAbstractButton(parent) { setText(t); }
QPushButton::~QPushButton() {}
bool QPushButton::event(QEvent *e) { return QAbstractButton::event(e); }
QSize QPushButton::sizeHint() const { return measure(this); }

// ---- layouts ----

QLayoutItem::~QLayoutItem() {}

QLayout::QLayout(QWidget *parent) : QObject(parent) {
    layouts[this] = {kn_node_new(KN_BOX, nullptr), {}, 0};
    if (parent) kn_append(node(parent), layouts[this].node);
}
QLayout::~QLayout() {
    kn_node_free(layouts[this].node);
    layouts.erase(this);
}
void QLayout::setContentsMargins(int l, int t, int r, int b) {
    layouts[this].margins = {l, t, r, b};
    kn_set_margins(layouts[this].node, l, t, r, b);
}

QBoxLayout::QBoxLayout(Direction d, QWidget *parent) : QLayout(parent) {
    if (d != TopToBottom) qFatal("libknight: only top-to-bottom layouts are implemented");
}
QBoxLayout::~QBoxLayout() {}
void QBoxLayout::setSpacing(int s) {
    layouts[this].spacing = s;
    kn_set_spacing(layouts[this].node, s);
}
void QBoxLayout::addWidget(QWidget *w, int, Qt::Alignment) {
    if (auto *p = qobject_cast<QWidget *>(parent())) w->setParent(p);
    kn_append(layouts[this].node, node(w));
}
QVBoxLayout::QVBoxLayout(QWidget *parent) : QBoxLayout(TopToBottom, parent) {}
QVBoxLayout::~QVBoxLayout() {}
