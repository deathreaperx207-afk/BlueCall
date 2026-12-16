#include "appcontroller.h"

#include <QAction>
#include <QApplication>
#include <QCoreApplication>
#include <QDBusConnection>
#include <QDBusInterface>
#include <QDBusMessage>
#include <QDebug>
#include <QIcon>
#include <QMenu>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QSystemTrayIcon>
#include <QStringList>
#include <cstdio>
#include <unistd.h>

namespace {
constexpr auto kBusName = "io.github.bluecall.BlueCall";
constexpr auto kObjectPath = "/io/github/bluecall/BlueCall";
constexpr auto kInterface = "io.github.bluecall.BlueCall1";
constexpr auto kVersion = BLUECALL_VERSION;

int remoteControl(const QString &method, const QList<QVariant> &arguments = {}) {
    const auto bus = QDBusConnection::sessionBus();
    if (!bus.isConnected()) {
        qCritical() << "bluecall-qt: the session D-Bus is unavailable";
        return 1;
    }
    QDBusInterface remote(QString::fromLatin1(kBusName), QString::fromLatin1(kObjectPath),
                          QString::fromLatin1(kInterface), bus);
    if (!remote.isValid()) {
        qCritical() << "bluecall-qt: no running BlueCall instance";
        return 1;
    }
    const QDBusMessage reply = remote.callWithArgumentList(QDBus::Block, method, arguments);
    if (reply.type() == QDBusMessage::ErrorMessage) {
        qCritical().noquote() << "bluecall-qt:" << reply.errorMessage();
        return 1;
    }
    return 0;
}

int commandLine(const QStringList &args) {
    if (args.isEmpty()) return -1;
    const QString command = args.first();
    if (command == QStringLiteral("--background") && args.size() == 1) return -1;
    if (command == QStringLiteral("--help") || command == QStringLiteral("-h")) {
        qInfo().noquote() << "BlueCall Qt\nUsage: bluecall-qt [--toggle-dialer | --show-dialer [keypad|recents|contacts] | --settings | --quit | --version]";
        return 0;
    }
    if (command == QStringLiteral("--version") || command == QStringLiteral("-V")) {
        qInfo().noquote() << "BlueCall " << kVersion;
        return 0;
    }
    if (command == QStringLiteral("--toggle-dialer")) return remoteControl(QStringLiteral("ToggleDialer"));
    if (command == QStringLiteral("--settings")) return remoteControl(QStringLiteral("ShowSettings"));
    if (command == QStringLiteral("--quit")) return remoteControl(QStringLiteral("Quit"));
    if (command == QStringLiteral("--show-dialer")) {
        const QString tab = args.size() > 1 && !args.at(1).startsWith(QLatin1Char('-')) ? args.at(1) : QString();
        return remoteControl(QStringLiteral("ShowDialer"), {tab});
    }
    if (command == QStringLiteral("--diagnose")) {
        qCritical() << "bluecall-qt: diagnostics are not ported yet";
        return 2;
    }
    qCritical().noquote() << "bluecall-qt: unknown option" << command;
    return 2;
}
}

int main(int argc, char *argv[]) {
    if (::geteuid() == 0) {
        qCritical() << "bluecall-qt: refusing to run as root; start it as your normal desktop user";
        return 1;
    }

    QStringList args;
    for (int i = 1; i < argc; ++i) args.append(QString::fromLocal8Bit(argv[i]));
    const bool background = args.size() == 1 && args.first() == QStringLiteral("--background");
    if (!args.isEmpty() && !background) {
        QCoreApplication commandApp(argc, argv);
        return commandLine(args);
    }

    std::fprintf(stderr, "BlueCall startup: constructing QApplication\n");
    std::fflush(stderr);
    QApplication app(argc, argv);
    std::fprintf(stderr, "BlueCall startup: QApplication constructed\n");
    std::fflush(stderr);
    QApplication::setQuitOnLastWindowClosed(false);
    QApplication::setApplicationName(QStringLiteral("BlueCall"));
    QApplication::setOrganizationName(QStringLiteral("BlueCall"));
    QQuickStyle::setStyle(QStringLiteral("Basic"));

    AppController controller;
    std::fprintf(stderr, "BlueCall startup: backendReady=%d startStatus=%d\n",
                 controller.backendReady(), bluecall_backend_last_start_status());
    std::fflush(stderr);
    if (!controller.backendReady() && bluecall_backend_last_start_status() == 1) return 0;
    QObject::connect(&controller, &AppController::backendQuitRequested, &app, &QCoreApplication::quit);

    QMenu trayMenu;
    QAction *openAction = trayMenu.addAction(QStringLiteral("Open BlueCall"));
    QAction *statusAction = trayMenu.addAction(controller.connectionStatus());
    statusAction->setEnabled(false);
    trayMenu.addSeparator();
    QAction *settingsAction = trayMenu.addAction(QStringLiteral("Settings"));
    QAction *autostartAction = trayMenu.addAction(QStringLiteral("Start on login"));
    autostartAction->setCheckable(true);
    trayMenu.addSeparator();
    QAction *quitAction = trayMenu.addAction(QStringLiteral("Quit"));

    QSystemTrayIcon tray(QIcon::fromTheme(QStringLiteral("bluecall")), &app);
    tray.setContextMenu(&trayMenu);
    tray.setToolTip(QStringLiteral("BlueCall · ") + controller.connectionStatus());
    tray.setVisible(QSystemTrayIcon::isSystemTrayAvailable());

    QObject::connect(openAction, &QAction::triggered, &controller, [&controller]() {
        controller.setTab(controller.currentTab());
    });
    QObject::connect(settingsAction, &QAction::triggered, &controller, [&controller]() {
        controller.setTab(QStringLiteral("settings"));
    });
    QObject::connect(autostartAction, &QAction::toggled, &controller, [&controller](bool enabled) {
        controller.setBooleanSetting(QStringLiteral("start_on_login"), enabled);
    });
    QObject::connect(quitAction, &QAction::triggered, &controller, &AppController::requestQuit);
    QObject::connect(&tray, &QSystemTrayIcon::activated, &controller,
                     [&controller](QSystemTrayIcon::ActivationReason reason) {
        if (reason == QSystemTrayIcon::Trigger || reason == QSystemTrayIcon::DoubleClick)
            controller.setTab(controller.currentTab());
    });
    QObject::connect(&controller, &AppController::connectionStatusChanged, &app,
                     [&controller, &tray, statusAction]() {
        statusAction->setText(controller.connectionStatus());
        tray.setToolTip(QStringLiteral("BlueCall · ") + controller.connectionStatus());
    });
    QObject::connect(&controller, &AppController::dataChanged, &app,
                     [&controller, autostartAction]() {
        const bool wasBlocked = autostartAction->blockSignals(true);
        autostartAction->setChecked(controller.settings().value(QStringLiteral("start_on_login")).toBool());
        autostartAction->blockSignals(wasBlocked);
    });
    QObject::connect(&controller, &AppController::callChanged, &app,
                     [&controller, &tray]() {
        const QString iconName = controller.incomingCall() ? QStringLiteral("bluecall-attention") : QStringLiteral("bluecall");
        tray.setIcon(QIcon::fromTheme(iconName));
    });

    std::fprintf(stderr, "BlueCall startup: constructing QQmlApplicationEngine\n");
    std::fflush(stderr);
    QQmlApplicationEngine engine;
    QObject::connect(&engine, &QQmlApplicationEngine::warnings, &app,
                     [](const QList<QQmlError> &warnings) {
        for (const QQmlError &warning : warnings) {
            std::fprintf(stderr, "BlueCall QML: %s\n", qPrintable(warning.toString()));
            std::fflush(stderr);
        }
    });
    engine.rootContext()->setContextProperty(QStringLiteral("bluecall"), &controller);
    engine.rootContext()->setContextProperty(QStringLiteral("bluecallBackground"), background);
    QObject::connect(&controller, &AppController::actionRejected, &app,
                     [](const QString &reason) { qWarning().noquote() << "BlueCall:" << reason; });
    std::fprintf(stderr, "BlueCall startup: calling loadFromModule\n");
    std::fflush(stderr);
    engine.loadFromModule(QStringLiteral("BlueCall"), QStringLiteral("Main"));
    const auto rootObjectCount = engine.rootObjects().size();
    std::fprintf(stderr, "BlueCall startup: loadFromModule returned, rootObjects=%lld\n",
                 static_cast<long long>(rootObjectCount));
    std::fflush(stderr);
    if (rootObjectCount == 0) {
        qCritical() << "BlueCall: QML engine produced no root objects";
        return 1;
    }
    return app.exec();
}
