#include "appcontroller.h"

#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>

int main(int argc, char *argv[]) {
    QGuiApplication app(argc, argv);
    QGuiApplication::setApplicationName(QStringLiteral("BlueCall"));
    QGuiApplication::setOrganizationName(QStringLiteral("BlueCall"));
    QQuickStyle::setStyle(QStringLiteral("Basic"));

    AppController controller;
    QQmlApplicationEngine engine;
    engine.rootContext()->setContextProperty(QStringLiteral("bluecall"), &controller);
    QObject::connect(&controller, &AppController::actionRejected, &app,
                     [](const QString &reason) { qWarning().noquote() << "BlueCall:" << reason; });
    engine.loadFromModule(QStringLiteral("BlueCall"), QStringLiteral("Main"));
    if (engine.rootObjects().isEmpty()) return 1;
    return app.exec();
}
