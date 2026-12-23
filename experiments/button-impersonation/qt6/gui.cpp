// SPDX-License-Identifier: LGPL-3.0-only OR GPL-2.0-only OR GPL-3.0-only
// The part of QtGui that a one-button app touches. QtCore is the real one.
#include <QCloseEvent>
#include <QFont>
#include <QGuiApplication>
#include <QPaintDevice>
#include <QPalette>
#include <QPixmap>
#include <QRegion>
#include <QWindow>

QPaintDevice::QPaintDevice() noexcept : painters(0) {}
QPaintDevice::~QPaintDevice() {}

QGuiApplication::QGuiApplication(int &argc, char **argv, int flags) : QCoreApplication(argc, argv, flags) {}
QGuiApplication::~QGuiApplication() {}
bool QGuiApplication::notify(QObject *o, QEvent *e) { return QCoreApplication::notify(o, e); }
bool QGuiApplication::event(QEvent *e) { return QCoreApplication::event(e); }
int QGuiApplication::exec() { return QCoreApplication::exec(); }

QCloseEvent::QCloseEvent() : QEvent(QEvent::Close) {}
QCloseEvent::~QCloseEvent() {}
QCloseEvent *QCloseEvent::clone() const { return new QCloseEvent(*this); }

// Never created here, but QGuiApplication's meta-object refers to QWindow.
QSurface::~QSurface() {}

// QWidgetData is public and holds one of each by value, so every widget needs
// them. They are empty: any real use ends in a stub.
class QFontPrivate { public: QAtomicInt ref; };
QFont::QFont() : resolve_mask(0) {}
QFont::~QFont() {}
QPalette::QPalette() : d(nullptr) {}
QPalette::~QPalette() {}

// Data that Qt's inline code and type registrations refer to. Unlike functions,
// data cannot be stubbed, so it has to exist even though this app never uses it.
const QRegion::QRegionData QRegion::shared_empty = {Q_BASIC_ATOMIC_INITIALIZER(-1), nullptr};
class QPlatformPixmap { public: QAtomicInt ref; };
QPixmap::~QPixmap() {}
