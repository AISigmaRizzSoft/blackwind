# SPDX-License-Identifier: MIT
LIB   := /usr/lib/x86_64-linux-gnu
INC   := /usr/include/x86_64-linux-gnu/qt6
MOC   := /usr/lib/qt6/libexec/moc
QT    := -std=c++17 -O2 -fPIC $(shell pkg-config --cflags Qt6Widgets)
GTK   := -O2 -fPIC $(shell pkg-config --cflags gtk4)
B     := build
GUI   := qguiapplication qwindow qscreen qfont qkeysequence qpalette
WID   := qsizepolicy qapplication qwidget qframe qlabel qabstractbutton qpushbutton qlayout qboxlayout
GUIO  := $(B)/gui.o $(GUI:%=$(B)/moc_%.o)
WIDO  := $(B)/widgets.o $(WID:%=$(B)/moc_%.o)
ENG   := $(B)/knight/libknight.so
LINK  := -shared -Wl,-z,defs -Wl,-rpath,'$$ORIGIN'

all: $(B)/close-window $(B)/counter-gtk4 $(B)/counter-qt6 $(B)/knight/libgtk-4.so.1 $(B)/knight/libQt6Widgets.so.6
$(B)/knight: ; mkdir -p $@

# Apps are built against the stock toolkits only.
$(B)/counter-gtk4: apps/counter-gtk4.c | $(B)/knight ; $(CC) -O2 $< -o $@ $$(pkg-config --cflags --libs gtk4)
$(B)/counter-qt6: apps/counter-qt6.cpp | $(B)/knight ; $(CXX) $(QT) $< -o $@ $$(pkg-config --libs Qt6Widgets)

$(ENG): engine/src/lib.rs engine/src/draw.rs engine/Cargo.toml | $(B)/knight
	cd engine && MAKEFLAGS= cargo build --release -q
	cp engine/target/release/libknight.so $@
$(B)/close-window: close-window.c | $(B)/knight ; $(CC) $< -o $@ -lX11
$(B)/missing.o: missing.c | $(B)/knight ; $(CC) -O2 -fPIC -c $< -o $@
$(B)/gtk.o: gtk4/gtk.c engine/knight.h | $(B)/knight ; $(CC) $(GTK) -c $< -o $@
$(B)/%.o: qt6/%.cpp engine/knight.h | $(B)/knight ; $(CXX) $(QT) -c $< -o $@
$(B)/moc_%.o: | $(B)/knight
	$(MOC) $$(ls $(INC)/QtWidgets/$*.h $(INC)/QtGui/$*.h 2>/dev/null) -o $(B)/moc_$*.cpp
	$(CXX) $(QT) -include qt6/moc_prelude.h -c $(B)/moc_$*.cpp -o $@

$(B)/knight/libgtk-4.so.1: $(B)/gtk.o $(B)/missing.o $(ENG) stubs.py
	python3 stubs.py $(LIB)/$(@F) $(B)/gtk-stubs $(B)/gtk.o
	$(CC) $(LINK) -Wl,-soname,$(@F) $(B)/gtk.o $(B)/missing.o $(B)/gtk-stubs.s -o $@ $(ENG) $$(pkg-config --libs gio-unix-2.0)
$(B)/knight/libQt6Gui.so.6: $(GUIO) $(B)/missing.o $(ENG) stubs.py
	python3 stubs.py $(LIB)/$(@F) $(B)/gui-stubs $(GUIO)
	$(CXX) $(LINK) -Wl,-soname,$(@F) -Wl,--version-script,$(B)/gui-stubs.map $(GUIO) $(B)/missing.o $(B)/gui-stubs.s -o $@ -lQt6Core
$(B)/knight/libQt6Widgets.so.6: $(WIDO) $(B)/missing.o $(B)/knight/libQt6Gui.so.6 stubs.py
	python3 stubs.py $(LIB)/$(@F) $(B)/widgets-stubs $(WIDO)
	$(CXX) $(LINK) -Wl,-soname,$(@F) -Wl,--version-script,$(B)/widgets-stubs.map $(WIDO) $(B)/missing.o $(B)/widgets-stubs.s -o $@ $(B)/knight/libQt6Gui.so.6 $(ENG) -lQt6Core

test: all ; ./test.sh
clean: ; rm -rf $(B) engine/target
.PHONY: all test clean
