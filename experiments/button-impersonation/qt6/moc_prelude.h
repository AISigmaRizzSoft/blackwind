// SPDX-License-Identifier: LGPL-3.0-only OR GPL-2.0-only OR GPL-3.0-only
// moc output needs complete types, and calls these private slots, which the
// public headers name in Q_PRIVATE_SLOT. Nothing here uses them.
#pragma once
#include <QtWidgets>
extern "C" [[noreturn]] void knight_missing(const char *);

struct QGuiApplicationPrivate {
    void _q_updateFocusObject(QObject *) { knight_missing(__func__); }
};
struct QWindowPrivate {
    QWindow *transientParent;
    void setTransientParent(QWindow *) { knight_missing(__func__); }
    void _q_clearAlert() { knight_missing(__func__); }
};
struct QWidgetPrivate {
    void _q_showIfNotHidden() { knight_missing(__func__); }
    QWindow *_q_closestWindowHandle() { knight_missing(__func__); }
};
struct QLabelPrivate {
    void _q_movieUpdated(const QRect &) { knight_missing(__func__); }
    void _q_movieResized(const QSize &) { knight_missing(__func__); }
    void _q_linkHovered(const QString &) { knight_missing(__func__); }
    void _q_buddyDeleted() { knight_missing(__func__); }
};
