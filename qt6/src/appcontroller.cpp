#include "appcontroller.h"

#include <QJsonDocument>
#include <QJsonObject>
#include <QJsonParseError>
#include <QStringList>

AppController::AppController(QObject *parent) : QObject(parent) {
    m_backend = bluecall_backend_new();
    if (!m_backend) {
        m_connectionStatus = QStringLiteral("Rust backend failed to start");
        return;
    }
    connect(&m_pollTimer, &QTimer::timeout, this, &AppController::refreshSnapshot);
    m_pollTimer.setInterval(250);
    m_pollTimer.start();
    refreshSnapshot();
}

AppController::~AppController() {
    m_pollTimer.stop();
    if (m_backend) bluecall_backend_free(m_backend);
}

void AppController::send(const QJsonObject &command) {
    if (!m_backend) {
        emit actionRejected(m_connectionStatus);
        return;
    }
    const QByteArray bytes = QJsonDocument(command).toJson(QJsonDocument::Compact);
    if (!bluecall_backend_send(m_backend, bytes.constData()))
        emit actionRejected(QStringLiteral("The backend rejected the UI request"));
}

void AppController::refreshSnapshot() {
    if (!m_backend) return;
    char *raw = bluecall_backend_snapshot(m_backend);
    if (!raw) return;
    const QByteArray bytes(raw);
    bluecall_backend_free_string(raw);
    QJsonParseError parseError;
    const QJsonDocument document = QJsonDocument::fromJson(bytes, &parseError);
    if (parseError.error != QJsonParseError::NoError || !document.isObject()) return;
    const QJsonObject next = document.object();
    if (next.value(QStringLiteral("quitRequested")).toBool() && !m_quitPending) {
        m_quitPending = true;
        emit backendQuitRequested();
    }

    const QString status = next.value(QStringLiteral("connectionStatus")).toString();
    const QString phone = next.value(QStringLiteral("selectedPhone")).toString();
    const bool callReady = next.value(QStringLiteral("callReady")).toBool();
    const bool floatingSupported = next.value(QStringLiteral("floatingSupported")).toBool();
    if (status != m_connectionStatus || phone != m_selectedPhone || callReady != m_callReady
        || floatingSupported != m_floatingSupported) {
        m_connectionStatus = status;
        m_selectedPhone = phone;
        m_callReady = callReady;
        m_floatingSupported = floatingSupported;
        emit connectionStatusChanged();
    }

    const bool active = next.value(QStringLiteral("callActive")).toBool();
    const bool incoming = next.value(QStringLiteral("incomingCall")).toBool();
    const QString name = next.value(QStringLiteral("callerName")).toString();
    const QString number = next.value(QStringLiteral("callerNumber")).toString();
    const QString duration = next.value(QStringLiteral("callDuration")).toString();
    const QString phase = next.value(QStringLiteral("call")).toObject().value(QStringLiteral("phase")).toString();
    if (active != m_callActive || incoming != m_incomingCall || name != m_callerName
        || number != m_callerNumber || duration != m_callDuration || phase != m_callPhase) {
        m_callActive = active;
        m_incomingCall = incoming;
        m_callerName = name;
        m_callerNumber = number;
        m_callDuration = duration;
        m_callPhase = phase;
        emit callChanged();
    }

    const bool muted = next.value(QStringLiteral("muted")).toBool();
    const bool muteAvailable = next.value(QStringLiteral("muteAvailable")).toBool();
    const bool audioOnPhone = next.value(QStringLiteral("audioOnPhone")).toBool();
    const bool transferAvailable = next.value(QStringLiteral("transferAvailable")).toBool();
    if (muted != m_muted || muteAvailable != m_muteAvailable || audioOnPhone != m_audioOnPhone
        || transferAvailable != m_transferAvailable) {
        m_muted = muted;
        m_muteAvailable = muteAvailable;
        m_audioOnPhone = audioOnPhone;
        m_transferAvailable = transferAvailable;
        emit audioStateChanged();
    }

    const QJsonArray suggestions = next.value(QStringLiteral("suggestions")).toArray();
    const QJsonArray contacts = next.value(QStringLiteral("contacts")).toArray();
    const QJsonArray recents = next.value(QStringLiteral("recents")).toArray();
    const QJsonArray statusRows = next.value(QStringLiteral("statusRows")).toArray();
    const QJsonObject settings = next.value(QStringLiteral("settings")).toObject();
    const QString currentTab = next.value(QStringLiteral("currentTab")).toString(QStringLiteral("keypad"));
    const bool dialerVisible = next.value(QStringLiteral("dialerVisible")).toBool();
    const bool contactsLoading = next.value(QStringLiteral("contactsLoading")).toBool();
    const bool recentsLoading = next.value(QStringLiteral("recentsLoading")).toBool();
    if (suggestions != m_suggestions || contacts != m_contacts || recents != m_recents
        || statusRows != m_statusRows || settings != m_settings || currentTab != m_currentTab || dialerVisible != m_dialerVisible || contactsLoading != m_contactsLoading || recentsLoading != m_recentsLoading) {
        m_suggestions = suggestions;
        m_contacts = contacts;
        m_recents = recents;
        m_statusRows = statusRows;
        m_settings = settings;
        m_currentTab = currentTab;
        m_dialerVisible = dialerVisible;
        m_contactsLoading = contactsLoading;
        m_recentsLoading = recentsLoading;
        emit dataChanged();
    }
}

void AppController::dial(const QString &number) {
    send({{QStringLiteral("action"), QStringLiteral("dial")}, {QStringLiteral("number"), number}});
}
void AppController::answer() { send({{QStringLiteral("action"), QStringLiteral("answer")}}); }
void AppController::decline() { send({{QStringLiteral("action"), QStringLiteral("decline")}}); }
void AppController::hangUp() { send({{QStringLiteral("action"), QStringLiteral("hangUp")}}); }
void AppController::sendDtmf(const QString &tone) {
    send({{QStringLiteral("action"), QStringLiteral("dtmf")}, {QStringLiteral("tone"), tone}});
}
void AppController::setMuted(bool muted) {
    send({{QStringLiteral("action"), QStringLiteral("setMuted")}, {QStringLiteral("muted"), muted}});
}
void AppController::transferAudio() { send({{QStringLiteral("action"), QStringLiteral("transferAudio")}}); }
void AppController::refreshContacts() { send({{QStringLiteral("action"), QStringLiteral("refreshContacts")}}); }
void AppController::refreshRecents() { send({{QStringLiteral("action"), QStringLiteral("refreshRecents")}}); }
void AppController::refreshDevices() { send({{QStringLiteral("action"), QStringLiteral("refreshDevices")}}); }
void AppController::setTab(const QString &tab) {
    send({{QStringLiteral("action"), QStringLiteral("setTab")}, {QStringLiteral("tab"), tab}});
}
void AppController::hideDialer() {
    send({{QStringLiteral("action"), QStringLiteral("hideDialer")}});
}
void AppController::requestQuit() {
    send({{QStringLiteral("action"), QStringLiteral("shutdown")}});
}
void AppController::setDialerInput(const QString &input) {
    send({{QStringLiteral("action"), QStringLiteral("setDialerInput")}, {QStringLiteral("input"), input}});
}
void AppController::setContactQuery(const QString &query) {
    send({{QStringLiteral("action"), QStringLiteral("searchContacts")}, {QStringLiteral("query"), query}});
}
void AppController::setRecentsQuery(const QString &query) {
    send({{QStringLiteral("action"), QStringLiteral("searchRecents")}, {QStringLiteral("query"), query}});
}
void AppController::setRecentsFilter(const QString &filter) {
    send({{QStringLiteral("action"), QStringLiteral("setRecentsFilter")}, {QStringLiteral("filter"), filter}});
}
void AppController::setCallExpanded(bool expanded) {
    send({{QStringLiteral("action"), expanded ? QStringLiteral("expandCall") : QStringLiteral("collapseCall")}});
}
void AppController::setBooleanSetting(const QString &key, bool value) {
    static const QStringList writableKeys{
        QStringLiteral("floating_enabled"),
        QStringLiteral("collapse_on_outside_click"),
        QStringLiteral("persist_cache"),
        QStringLiteral("match_callers_to_contacts"),
        QStringLiteral("manage_audio_routing"),
        QStringLiteral("animations"),
        QStringLiteral("start_on_login"),
    };
    if (!writableKeys.contains(key) || m_settings.isEmpty()) return;
    QJsonObject settings = m_settings;
    settings.insert(key, value);
    m_settings = settings;
    emit dataChanged();
    send({{QStringLiteral("action"), QStringLiteral("updateSettings")},
          {QStringLiteral("settings"), settings}});
}
