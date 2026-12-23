// SPDX-License-Identifier: MIT
// An ordinary Qt6 app. Knows nothing about BlackWind.
#include <QApplication>
#include <QCloseEvent>
#include <QLabel>
#include <QPushButton>
#include <QVBoxLayout>
#include <cstdio>

// Overriding virtuals puts Qt's class sizes and vtable order into this binary.
class WideButton : public QPushButton {
public:
    using QPushButton::QPushButton;
    QSize sizeHint() const override { return QPushButton::sizeHint().expandedTo(QSize(200, 0)); }
};

class CounterWindow : public QWidget {
    QLabel *label = new QLabel("Clicked 0 times");
    int clicks = 0;

public:
    CounterWindow() {
        auto *button = new WideButton("Click me");
        auto *layout = new QVBoxLayout(this);
        layout->setContentsMargins(24, 24, 24, 24);
        layout->setSpacing(12);
        label->setAlignment(Qt::AlignCenter);
        layout->addWidget(label);
        layout->addWidget(button);
        connect(button, &QPushButton::clicked, this, [this] {
            label->setText(QString("Clicked %1 times").arg(++clicks));
            printf("clicked %d\n", clicks);
            fflush(stdout);
        });
        setWindowTitle("Counter");
    }

protected:
    void closeEvent(QCloseEvent *e) override {
        printf("closing\n");
        QWidget::closeEvent(e);
    }
};

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    CounterWindow w;
    w.show();
    return app.exec();
}
