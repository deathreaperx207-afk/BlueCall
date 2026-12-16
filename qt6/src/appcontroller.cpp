#include "appcontroller.h"

AppController::AppController(QObject *parent) : QObject(parent) {}

void AppController::dial(const QString &) { emit actionRejected(m_connectionStatus); }
void AppController::answer() { emit actionRejected(m_connectionStatus); }
void AppController::decline() { emit actionRejected(m_connectionStatus); }
void AppController::hangUp() { emit actionRejected(m_connectionStatus); }
void AppController::sendDtmf(const QString &) { emit actionRejected(m_connectionStatus); }
void AppController::setMuted(bool) { emit actionRejected(m_connectionStatus); }
void AppController::transferAudio() { emit actionRejected(m_connectionStatus); }
void AppController::refreshContacts() { emit actionRejected(m_connectionStatus); }
