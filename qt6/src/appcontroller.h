#pragma once

#include "bluecall_backend.h"

#include <QJsonArray>
#include <QJsonObject>
#include <QObject>
#include <QString>
#include <QTimer>

class AppController final : public QObject {
    Q_OBJECT
    Q_PROPERTY(bool backendReady READ backendReady NOTIFY backendReadyChanged)
    Q_PROPERTY(bool callReady READ callReady NOTIFY connectionStatusChanged)
    Q_PROPERTY(bool floatingSupported READ floatingSupported NOTIFY connectionStatusChanged)
    Q_PROPERTY(QString connectionStatus READ connectionStatus NOTIFY connectionStatusChanged)
    Q_PROPERTY(QString selectedPhone READ selectedPhone NOTIFY connectionStatusChanged)
    Q_PROPERTY(QString currentTab READ currentTab NOTIFY dataChanged)
    Q_PROPERTY(bool dialerVisible READ dialerVisible NOTIFY dataChanged)
    Q_PROPERTY(bool callActive READ callActive NOTIFY callChanged)
    Q_PROPERTY(bool incomingCall READ incomingCall NOTIFY callChanged)
    Q_PROPERTY(QString callerName READ callerName NOTIFY callChanged)
    Q_PROPERTY(QString callerNumber READ callerNumber NOTIFY callChanged)
    Q_PROPERTY(QString callDuration READ callDuration NOTIFY callChanged)
    Q_PROPERTY(QString callPhase READ callPhase NOTIFY callChanged)
    Q_PROPERTY(bool muted READ muted NOTIFY audioStateChanged)
    Q_PROPERTY(bool muteAvailable READ muteAvailable NOTIFY audioStateChanged)
    Q_PROPERTY(bool audioOnPhone READ audioOnPhone NOTIFY audioStateChanged)
    Q_PROPERTY(bool transferAvailable READ transferAvailable NOTIFY audioStateChanged)
    Q_PROPERTY(QJsonArray suggestions READ suggestions NOTIFY dataChanged)
    Q_PROPERTY(QJsonArray contacts READ contacts NOTIFY dataChanged)
    Q_PROPERTY(QJsonArray recents READ recents NOTIFY dataChanged)
    Q_PROPERTY(QJsonArray statusRows READ statusRows NOTIFY dataChanged)
    Q_PROPERTY(QJsonObject settings READ settings NOTIFY dataChanged)
    Q_PROPERTY(bool contactsLoading READ contactsLoading NOTIFY dataChanged)
    Q_PROPERTY(bool recentsLoading READ recentsLoading NOTIFY dataChanged)

public:
    explicit AppController(QObject *parent = nullptr);
    ~AppController() override;

    bool backendReady() const { return m_backend != nullptr; }
    bool callReady() const { return m_callReady; }
    bool floatingSupported() const { return m_floatingSupported; }
    QString connectionStatus() const { return m_connectionStatus; }
    QString selectedPhone() const { return m_selectedPhone; }
    QString currentTab() const { return m_currentTab; }
    bool dialerVisible() const { return m_dialerVisible; }
    bool callActive() const { return m_callActive; }
    bool incomingCall() const { return m_incomingCall; }
    QString callerName() const { return m_callerName; }
    QString callerNumber() const { return m_callerNumber; }
    QString callDuration() const { return m_callDuration; }
    QString callPhase() const { return m_callPhase; }
    bool muted() const { return m_muted; }
    bool muteAvailable() const { return m_muteAvailable; }
    bool audioOnPhone() const { return m_audioOnPhone; }
    bool transferAvailable() const { return m_transferAvailable; }
    QJsonArray suggestions() const { return m_suggestions; }
    QJsonArray contacts() const { return m_contacts; }
    QJsonArray recents() const { return m_recents; }
    QJsonArray statusRows() const { return m_statusRows; }
    QJsonObject settings() const { return m_settings; }
    bool contactsLoading() const { return m_contactsLoading; }
    bool recentsLoading() const { return m_recentsLoading; }

    Q_INVOKABLE void dial(const QString &number);
    Q_INVOKABLE void answer();
    Q_INVOKABLE void decline();
    Q_INVOKABLE void hangUp();
    Q_INVOKABLE void sendDtmf(const QString &tone);
    Q_INVOKABLE void setMuted(bool muted);
    Q_INVOKABLE void transferAudio();
    Q_INVOKABLE void refreshContacts();
    Q_INVOKABLE void refreshRecents();
    Q_INVOKABLE void refreshDevices();
    Q_INVOKABLE void setTab(const QString &tab);
    Q_INVOKABLE void hideDialer();
    Q_INVOKABLE void requestQuit();
    Q_INVOKABLE void setDialerInput(const QString &input);
    Q_INVOKABLE void setContactQuery(const QString &query);
    Q_INVOKABLE void setRecentsQuery(const QString &query);
    Q_INVOKABLE void setRecentsFilter(const QString &filter);
    Q_INVOKABLE void setCallExpanded(bool expanded);
    Q_INVOKABLE void setBooleanSetting(const QString &key, bool value);

signals:
    void backendReadyChanged();
    void connectionStatusChanged();
    void callChanged();
    void audioStateChanged();
    void dataChanged();
    void actionRejected(const QString &reason);
    void backendQuitRequested();

private slots:
    void refreshSnapshot();

private:
    void send(const QJsonObject &command);

    BlueCallBackend *m_backend{nullptr};
    QTimer m_pollTimer;
    QString m_connectionStatus{QStringLiteral("Starting Rust backend…")};
    QString m_selectedPhone{QStringLiteral("No paired phone")};
    QString m_currentTab{QStringLiteral("keypad")};
    bool m_dialerVisible{false};
    QString m_callerName;
    QString m_callerNumber;
    QString m_callDuration{QStringLiteral("00:00")};
    QString m_callPhase;
    QJsonArray m_suggestions;
    QJsonArray m_contacts;
    QJsonArray m_recents;
    QJsonArray m_statusRows;
    QJsonObject m_settings;
    bool m_callReady{false};
    bool m_floatingSupported{false};
    bool m_callActive{false};
    bool m_incomingCall{false};
    bool m_muted{false};
    bool m_muteAvailable{false};
    bool m_audioOnPhone{false};
    bool m_transferAvailable{false};
    bool m_contactsLoading{false};
    bool m_recentsLoading{false};
    bool m_quitPending{false};
};
