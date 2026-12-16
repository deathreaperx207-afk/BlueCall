#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QTimer>
#include <QUrl>
#include <QStringLiterals>

int main(int argc, char *argv[]) {
    QGuiApplication app(argc, argv);
    QGuiApplication::setApplicationName(QStringLiteral("BlueCall"));
    QGuiApplication::setOrganizationDomain(QStringLiteral("io.github.bluecall"));
    QQuickStyle::setStyle(QStringLiteral("Basic"));
    QQmlApplicationEngine engine;
    const QUrl url(u"qrc:/qt/qml/BlueCall/qml/Main.qml"_qs);
    bool smoke = false;
    for (int i = 1; i < argc; ++i)
        smoke = smoke || QByteArray(argv[i]) == QByteArrayLiteral("--smoke");
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed,
                     &app, [] { QCoreApplication::exit(EXIT_FAILURE); },
                     Qt::QueuedConnection);
    engine.load(url);
    if (smoke) {
        if (engine.rootObjects().isEmpty())
            return EXIT_FAILURE;
        QTimer::singleShot(350, &app, &QCoreApplication::quit);
    }
    return app.exec();
}
