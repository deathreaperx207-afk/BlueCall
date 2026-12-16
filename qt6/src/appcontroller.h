#pragma once

#include <QObject>
#include <QString>

// UI-facing contract for the Rust service layer. The imported backend is not
// yet connected in this migration scaffold, so the safe default is unavailable.
class AppController final : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool backendReady READ backendReady NOTIFY backendReadyChanged)
    Q_PROPERTY(QString connectionStatus READ connectionStatus NOTIFY connectionStatusChanged)
    Q_PROPERTY(bool callActive READ callActive NOTIFY callChanged)
    Q_PROPERTY(bool incomingCall READ incomingCall NOTIFY callChanged)
    Q_PROPERTY(QString callerName READ callerName NOTIFY callChanged)
    Q_PROPERTY(QString callerNumber READ callerNumber NOTIFY callChanged)
    Q_PROPERTY(QString callDuration READ callDuration NOTIFY callChanged)
    Q_PROPERTY(bool muted READ muted NOTIFY audioStateChanged)
    Q_PROPERTY(bool audioOnPhone READ audioOnPhone NOTIFY audioStateChanged)

public:
    explicit AppController(QObject *parent = nullptr);

    bool backendReady() const { return false; }
    QString connectionStatus() const { return m_connectionStatus; }
    bool callActive() const { return false; }
    bool incomingCall() const { return false; }
    QString callerName() const { return {}; }
    QString callerNumber() const { return {}; }
    QString callDuration() const { return QStringLiteral("00:00"); }
    bool muted() const { return false; }
    bool audioOnPhone() const { return false; }

    Q_INVOKABLE void dial(const QString &number);
    Q_INVOKABLE void answer();
    Q_INVOKABLE void decline();
    Q_INVOKABLE void hangUp();
    Q_INVOKABLE void sendDtmf(const QString &tone);
    Q_INVOKABLE void setMuted(bool muted);
    Q_INVOKABLE void transferAudio();
    Q_INVOKABLE void refreshContacts();

signals:
    void backendReadyChanged();
    void connectionStatusChanged();
    void callChanged();
    void audioStateChanged();
    void actionRejected(const QString &reason);
    void dialRequested(const QString &number);
    void answerRequested();
    void declineRequested();
    void hangUpRequested();
    void dtmfRequested(const QString &tone);
    void muteRequested(bool muted);
    void audioTransferRequested();
    void contactsRefreshRequested();

private:
    QString m_connectionStatus{QStringLiteral("Backend integration pending")};
};
