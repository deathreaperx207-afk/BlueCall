cmake_minimum_required(VERSION 3.21)
project(BlueCallQt VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)
set(CMAKE_AUTOUIC ON)

find_package(Qt6 6.5 REQUIRED COMPONENTS Quick QuickControls2 DBus)
qt_standard_project_setup(REQUIRES 6.5)

qt_add_executable(bluecall-qt
    src/main.cpp
    src/appcontroller.cpp
    src/appcontroller.h
)
qt_add_qml_module(bluecall-qt
    URI BlueCall
    VERSION 1.0
    QML_FILES
        qml/Main.qml
        qml/CallCapsule.qml
        qml/CallCard.qml
        qml/KeypadPage.qml
        qml/RecentsPage.qml
        qml/ContactsPage.qml
        qml/SettingsPage.qml
        qml/Components/BottomNav.qml
        qml/Components/RoundAction.qml
)
target_link_libraries(bluecall-qt PRIVATE
    Qt6::Quick Qt6::QuickControls2 Qt6::DBus
)
target_compile_definitions(bluecall-qt PRIVATE QT_NO_CAST_FROM_ASCII QT_NO_CAST_TO_ASCII)

include(GNUInstallDirs)
install(TARGETS bluecall-qt RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
install(FILES packaging/bluecall-qt.desktop DESTINATION ${CMAKE_INSTALL_DATADIR}/applications)
install(FILES packaging/bluecall.svg DESTINATION ${CMAKE_INSTALL_DATADIR}/icons/hicolor/scalable/apps)
install(FILES packaging/bluecall-qt.metainfo.xml DESTINATION ${CMAKE_INSTALL_DATADIR}/metainfo)
install(FILES packaging/LICENSE DESTINATION ${CMAKE_INSTALL_DATADIR}/licenses/bluecall-qt-preview)

include(CTest)
if(BUILD_TESTING)
    find_package(Python3 COMPONENTS Interpreter REQUIRED)
    add_test(NAME qml-layout-regressions
        COMMAND ${Python3_EXECUTABLE} ${CMAKE_CURRENT_SOURCE_DIR}/tests/layout_regressions.py ${CMAKE_CURRENT_SOURCE_DIR})
endif()
