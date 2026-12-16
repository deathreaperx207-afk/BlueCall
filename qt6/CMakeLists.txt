cmake_minimum_required(VERSION 3.21)
project(BlueCallQt VERSION 0.1.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)
set(CMAKE_AUTOUIC ON)

find_package(Qt6 6.5 REQUIRED COMPONENTS Quick QuickControls2 DBus Widgets)
find_package(PkgConfig REQUIRED)
find_package(Threads REQUIRED)
pkg_check_modules(PIPEWIRE REQUIRED IMPORTED_TARGET libpipewire-0.3)
find_program(CARGO_EXECUTABLE cargo REQUIRED)
qt_standard_project_setup(REQUIRES 6.5)

set(BLUECALL_RUST_TARGET_DIR "${CMAKE_CURRENT_BINARY_DIR}/cargo-target")
set(BLUECALL_RUST_ARCHIVE "${BLUECALL_RUST_TARGET_DIR}/release/libbluecall_qt_backend.a")
file(GLOB_RECURSE BLUECALL_RUST_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/backend/src/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/backend/Cargo.toml"
    "${CMAKE_CURRENT_SOURCE_DIR}/backend/Cargo.lock"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/audio/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/bluetooth/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/bus.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/config.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/contacts/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/control.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/core/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/error.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/notifications.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/logging.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/pbap/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/portal.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/power.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/recents/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/../reference/gtk4-rust/src/telephony/*.rs")
add_custom_command(OUTPUT "${BLUECALL_RUST_ARCHIVE}"
    COMMAND "${CARGO_EXECUTABLE}" build --release --locked
            --manifest-path "${CMAKE_CURRENT_SOURCE_DIR}/backend/Cargo.toml"
            --target-dir "${BLUECALL_RUST_TARGET_DIR}"
    DEPENDS ${BLUECALL_RUST_SOURCES}
    WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/backend"
    COMMENT "Building BlueCall's reused Rust service backend"
    VERBATIM)
add_custom_target(bluecall-rust-backend DEPENDS "${BLUECALL_RUST_ARCHIVE}")

qt_add_executable(bluecall-qt
    src/main.cpp
    src/appcontroller.cpp
    src/appcontroller.h
    backend/include/bluecall_backend.h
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
add_dependencies(bluecall-qt bluecall-rust-backend)
target_include_directories(bluecall-qt PRIVATE backend/include)
target_link_libraries(bluecall-qt PRIVATE
    Qt6::Quick Qt6::QuickControls2 Qt6::DBus Qt6::Widgets
    "${BLUECALL_RUST_ARCHIVE}" PkgConfig::PIPEWIRE Threads::Threads
    ${CMAKE_DL_LIBS} m rt
)
target_compile_definitions(bluecall-qt PRIVATE
    QT_NO_CAST_FROM_ASCII QT_NO_CAST_TO_ASCII
    BLUECALL_VERSION="${PROJECT_VERSION}")

include(GNUInstallDirs)
install(TARGETS bluecall-qt RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
install(CODE "
    file(REMOVE \"\$ENV{DESTDIR}${CMAKE_INSTALL_PREFIX}/${CMAKE_INSTALL_BINDIR}/bluecall\")
    file(CREATE_LINK \"bluecall-qt\" \"\$ENV{DESTDIR}${CMAKE_INSTALL_PREFIX}/${CMAKE_INSTALL_BINDIR}/bluecall\" SYMBOLIC)
")
install(FILES packaging/bluecall-qt.desktop DESTINATION ${CMAKE_INSTALL_DATADIR}/applications)
install(FILES packaging/bluecall-qt-autostart.desktop
    DESTINATION ${CMAKE_INSTALL_SYSCONFDIR}/xdg/autostart RENAME bluecall-qt.desktop)
install(FILES packaging/bluecall.svg DESTINATION ${CMAKE_INSTALL_DATADIR}/icons/hicolor/scalable/apps)
install(FILES packaging/bluecall-qt.metainfo.xml DESTINATION ${CMAKE_INSTALL_DATADIR}/metainfo)
install(FILES packaging/LICENSE DESTINATION ${CMAKE_INSTALL_DATADIR}/licenses/bluecall-qt-preview)

include(CTest)
if(BUILD_TESTING)
    find_package(Python3 COMPONENTS Interpreter REQUIRED)
    add_test(NAME backend-unit-tests
        COMMAND "${CARGO_EXECUTABLE}" test
                --manifest-path "${CMAKE_CURRENT_SOURCE_DIR}/backend/Cargo.toml"
                --locked --target-dir "${BLUECALL_RUST_TARGET_DIR}")
    add_test(NAME qml-layout-regressions
        COMMAND ${Python3_EXECUTABLE} ${CMAKE_CURRENT_SOURCE_DIR}/tests/layout_regressions.py ${CMAKE_CURRENT_SOURCE_DIR})
endif()
