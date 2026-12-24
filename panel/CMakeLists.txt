cmake_minimum_required(VERSION 3.16)
project(frameeyeosc-panel LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

# The panel ships in the same tarball as frameeyeosc, so it takes its version from Cargo.toml
file(STRINGS "${CMAKE_CURRENT_SOURCE_DIR}/../Cargo.toml" CARGO_VERSION_LINE REGEX "^version = \"[^\"]+\"" LIMIT_COUNT 1)
string(REGEX REPLACE "^version = \"([^\"]+)\".*" "\\1" FRAMEEYEOSC_VERSION "${CARGO_VERSION_LINE}")
if(NOT FRAMEEYEOSC_VERSION)
  message(FATAL_ERROR "Could not read the version from ../Cargo.toml")
endif()
# The update checker shared with the other Frame apps (copied by frame-updater's sync.sh)
set(FRAME_UPDATER_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../vendor/frame-updater")
# The other Frame apps' list and their installer in Konsole, shared with the other Frame apps (copied by frame-apps'
# sync.sh)
set(FRAME_APPS_DIR "${CMAKE_CURRENT_SOURCE_DIR}/../vendor/frame-apps")
set(FRAME_APPS_SOURCES
  ${FRAME_APPS_DIR}/cpp/frame_apps.cpp
  ${FRAME_APPS_DIR}/cpp/frame_apps_data.cpp
  ${FRAME_APPS_DIR}/cpp/frame_apps_catalog.cpp
  ${FRAME_APPS_DIR}/cpp/frame_apps_icons.cpp
  ${FRAME_APPS_DIR}/cpp/frame_apps_cairo.cpp
)

# The OpenVR library that ships with SteamVR (its path on the Frame's SteamOS)
set(OPENVR_LIB_DIR "/opt/steamvr/bin/linuxarm64" CACHE PATH "Directory containing libopenvr_api.so")

find_package(PkgConfig REQUIRED)
find_package(Threads REQUIRED)
pkg_check_modules(CAIRO REQUIRED IMPORTED_TARGET cairo)
pkg_check_modules(FREETYPE REQUIRED IMPORTED_TARGET freetype2)
pkg_check_modules(VULKAN REQUIRED IMPORTED_TARGET vulkan)

add_executable(frameeyeosc-panel
  src/main.cpp
  src/action_socket.cpp
  src/auto_recenter.cpp
  src/autostart.cpp
  src/changelog.cpp
  src/command.cpp
  src/config.cpp
  src/contrib.cpp
  src/diag.cpp
  src/draw.cpp
  src/eyecam.cpp
  src/eye_preview.cpp
  src/extras.cpp
  src/eye_rate.cpp
  src/gaze_dots.cpp
  src/gaze_fit.cpp
  src/gaze_measure.cpp
  src/fit_text.cpp
  src/host_entry.cpp
  src/i18n.cpp
  src/icons.cpp
  src/intro.cpp
  src/ipd_estimate.cpp
  src/ipd_screen.cpp
  src/json.cpp
  src/model.cpp
  src/panel.cpp
  src/recorder.cpp
  src/report.cpp
  src/setup_tools.cpp
  src/slip_check.cpp
  src/reseat_check.cpp
  src/guest_test.cpp
  src/sounds.cpp
  src/status.cpp
  src/stored.cpp
  src/target.cpp
  src/text_layout.cpp
  src/theme.cpp
  src/ui_state.cpp
  src/vk_texture.cpp
  src/vr_overlay.cpp
  ${FRAME_UPDATER_DIR}/cpp/update_check.cpp
  ${FRAME_APPS_SOURCES}
)
target_include_directories(frameeyeosc-panel PRIVATE third_party/openvr ${FRAME_UPDATER_DIR}/cpp ${FRAME_APPS_DIR}/cpp)
target_compile_definitions(frameeyeosc-panel PRIVATE FRAMEEYEOSC_VERSION="${FRAMEEYEOSC_VERSION}")
target_compile_options(frameeyeosc-panel PRIVATE -Wall -Wextra)
target_link_libraries(frameeyeosc-panel PRIVATE
  PkgConfig::CAIRO
  PkgConfig::FREETYPE
  PkgConfig::VULKAN
  Threads::Threads
  "${OPENVR_LIB_DIR}/libopenvr_api.so"
)
# Use SteamVR's own library at run time too
set_target_properties(frameeyeosc-panel PROPERTIES
  BUILD_RPATH "${OPENVR_LIB_DIR}"
  INSTALL_RPATH "${OPENVR_LIB_DIR}"
)

install(TARGETS frameeyeosc-panel RUNTIME DESTINATION bin)

# The gaze fit's logic, tested without OpenVR: panel/build/gaze-fit-test (or ctest)
add_executable(gaze-fit-test tests/gaze_fit_test.cpp src/gaze_fit.cpp src/status.cpp src/json.cpp)
target_include_directories(gaze-fit-test PRIVATE src)
target_compile_options(gaze-fit-test PRIVATE -Wall -Wextra)
enable_testing()
add_test(NAME gaze-fit COMMAND gaze-fit-test)

# The debug gaze dots' packet, geometry and socket, tested without OpenVR: panel/build/gaze-dots-test
add_executable(gaze-dots-test tests/gaze_dots_test.cpp src/gaze_dots.cpp src/gaze_fit.cpp src/status.cpp src/json.cpp)
target_include_directories(gaze-dots-test PRIVATE src)
target_compile_options(gaze-dots-test PRIVATE -Wall -Wextra)
add_test(NAME gaze-dots COMMAND gaze-dots-test)

# The gaze error check's datagram, timing, scores and record files, tested without OpenVR: panel/build/measure-test
add_executable(measure-test tests/measure_test.cpp src/gaze_measure.cpp src/json.cpp src/i18n.cpp src/icons.cpp)
target_include_directories(measure-test PRIVATE src)
target_compile_options(measure-test PRIVATE -Wall -Wextra)
add_test(NAME measure COMMAND measure-test)

# The headset slip test's steps, timing, per-direction scores and record files, tested without OpenVR:
# panel/build/slip-test
add_executable(slip-test tests/slip_check_test.cpp src/slip_check.cpp src/gaze_measure.cpp src/json.cpp src/i18n.cpp
  src/icons.cpp)
target_include_directories(slip-test PRIVATE src)
target_compile_options(slip-test PRIVATE -Wall -Wextra)
add_test(NAME slip COMMAND slip-test)

# The headset re-seat test's steps, waiting for the eyes after each re-seat, per-round scores and record files, tested
# without OpenVR: panel/build/reseat-test
add_executable(reseat-test tests/reseat_check_test.cpp src/reseat_check.cpp src/gaze_measure.cpp src/json.cpp
  src/i18n.cpp src/icons.cpp)
target_include_directories(reseat-test PRIVATE src)
target_compile_options(reseat-test PRIVATE -Wall -Wextra)
add_test(NAME reseat COMMAND reseat-test)

# The guest eye test without OpenVR: its plan, a whole run on a made-up clock, its scores and files, and a whole session
# on real folders under /tmp proving the owner's files stay byte for byte as they were: panel/build/guest-test
add_executable(guest-test tests/guest_test_test.cpp src/guest_test.cpp src/gaze_measure.cpp src/json.cpp
  src/i18n.cpp src/icons.cpp src/status.cpp)
# (guest_test.cpp reads panel.h for the presses refused while the owner's learning is held; its headers only)
target_include_directories(guest-test PRIVATE src ${FRAME_UPDATER_DIR}/cpp ${FRAME_APPS_DIR}/cpp)
target_compile_options(guest-test PRIVATE -Wall -Wextra)
add_test(NAME guest COMMAND guest-test)

# The eye preview without cairo or OpenVR: which values drive the drawn eyes, the lids' and pupil's geometry, eyecam-rec's
# preview file (made-up pictures in a folder under /tmp: its checks, the seqlock, a replaced or removed file), when the
# pictures can show and "preview on" / "off": panel/build/eye-preview-test
add_executable(eye-preview-test tests/eye_preview_test.cpp src/eye_preview.cpp src/gaze_dots.cpp src/eyecam.cpp
  src/i18n.cpp src/json.cpp src/setup_tools.cpp src/recorder.cpp)
target_include_directories(eye-preview-test PRIVATE src)
target_compile_options(eye-preview-test PRIVATE -Wall -Wextra)
target_link_libraries(eye-preview-test PRIVATE Threads::Threads)
add_test(NAME eye-preview COMMAND eye-preview-test)

# The eye fit's sound cues (the WAV files and which cue goes with which moment), without playing: panel/build/sounds-test
add_executable(sounds-test tests/sounds_test.cpp src/sounds.cpp src/gaze_fit.cpp src/status.cpp src/json.cpp)
target_include_directories(sounds-test PRIVATE src)
target_compile_options(sounds-test PRIVATE -Wall -Wextra)
add_test(NAME sounds COMMAND sounds-test)

# The IPD estimate (the factory calibration's geometry, a pupil's place, the gates, what the guide says, eyecam-rec's
# live file), without OpenVR: panel/build/ipd-test
add_executable(ipd-test tests/ipd_estimate_test.cpp src/ipd_estimate.cpp src/json.cpp)
target_include_directories(ipd-test PRIVATE src)
target_compile_options(ipd-test PRIVATE -Wall -Wextra)
add_test(NAME ipd COMMAND ipd-test)

# "Measure IPD"'s screen without OpenVR or cairo (ipd_screen.h): the dot, the target said once, the setting followed,
# couldn't measure, again and close, on a made-up clock: panel/build/ipd-screen-test
add_executable(ipd-screen-test tests/ipd_screen_test.cpp src/ipd_screen.cpp src/ipd_estimate.cpp src/json.cpp
  src/i18n.cpp src/icons.cpp)
target_include_directories(ipd-screen-test PRIVATE src)
target_compile_options(ipd-screen-test PRIVATE -Wall -Wextra)
add_test(NAME ipd-screen COMMAND ipd-screen-test)

# Re-centering by itself when the headset is put on (when it arms and fires), without OpenVR:
# panel/build/auto-recenter-test
add_executable(auto-recenter-test tests/auto_recenter_test.cpp src/auto_recenter.cpp)
target_include_directories(auto-recenter-test PRIVATE src)
target_compile_options(auto-recenter-test PRIVATE -Wall -Wextra)
add_test(NAME auto-recenter COMMAND auto-recenter-test)

# Actions from outside the panel (frameeyeosc-panel --action): what each one does in each state (the exit codes), the
# reply line, the command against no panel, a stale socket, a silent or broken one, and the panel's socket with real
# connections (made in the current folder): panel/build/action-socket-test
add_executable(action-socket-test tests/action_socket_test.cpp src/action_socket.cpp)
target_include_directories(action-socket-test PRIVATE src)
target_compile_options(action-socket-test PRIVATE -Wall -Wextra)
target_link_libraries(action-socket-test PRIVATE Threads::Threads)
add_test(NAME action-socket COMMAND action-socket-test)

# The eye log: starting, stopping and reaping the recording child (a stand-in, or a real frameeyeosc given as the
# argument): panel/build/recorder-test [target/release/frameeyeosc]
add_executable(recorder-test tests/recorder_test.cpp src/recorder.cpp)
target_include_directories(recorder-test PRIVATE src)
target_compile_options(recorder-test PRIVATE -Wall -Wextra)
add_test(NAME recorder COMMAND recorder-test)

# SteamVR's eye camera speed (eye_rate.{h,cpp}: when the left column offers "Set 90", the confirmation and "not taken"
# after it, "Having trouble"'s choice), without OpenVR: panel/build/eye-rate-test
add_executable(eye-rate-test tests/eye_rate_test.cpp src/eye_rate.cpp src/status.cpp src/json.cpp)
target_include_directories(eye-rate-test PRIVATE src)
target_compile_options(eye-rate-test PRIVATE -Wall -Wextra)
add_test(NAME eye-rate COMMAND eye-rate-test)

# The shared rules: what an eye fit writes and "Reset" clears, the re-wear fit auto_recenter asks for, the output
# cards' arguments: panel/build/model-test
add_executable(model-test tests/model_test.cpp src/model.cpp src/config.cpp src/json.cpp src/gaze_fit.cpp
  src/status.cpp src/extras.cpp src/host_entry.cpp ${FRAME_UPDATER_DIR}/cpp/update_check.cpp)
target_include_directories(model-test PRIVATE src ${FRAME_UPDATER_DIR}/cpp ${FRAME_APPS_DIR}/cpp)
target_compile_options(model-test PRIVATE -Wall -Wextra)
add_test(NAME model COMMAND model-test)

# The Eyelids and eye cameras tabs as drawn (案E: the widening slider's routing, "Fine-tune", the moved sensitivity
# slider, a setting's slider), the other Frame apps' row, list and confirmation, and the eye preview's sheet: panel/build/panel-test, run right after it is built (it renders with the panel's fonts)
add_executable(panel-test tests/panel_test.cpp
  src/autostart.cpp
  src/changelog.cpp
  src/command.cpp
  src/config.cpp
  src/contrib.cpp
  src/diag.cpp
  src/draw.cpp
  src/eyecam.cpp
  src/eye_preview.cpp
  src/extras.cpp
  src/eye_rate.cpp
  src/fit_text.cpp
  src/gaze_fit.cpp
  src/gaze_measure.cpp
  src/host_entry.cpp
  src/i18n.cpp
  src/icons.cpp
  src/intro.cpp
  src/ipd_estimate.cpp
  src/ipd_screen.cpp
  src/json.cpp
  src/model.cpp
  src/panel.cpp
  src/recorder.cpp
  src/report.cpp
  src/setup_tools.cpp
  src/slip_check.cpp
  src/reseat_check.cpp
  src/guest_test.cpp
  src/status.cpp
  src/target.cpp
  src/text_layout.cpp
  src/theme.cpp
  src/ui_state.cpp
  ${FRAME_UPDATER_DIR}/cpp/update_check.cpp
  ${FRAME_APPS_SOURCES}
)
target_include_directories(panel-test PRIVATE src ${FRAME_UPDATER_DIR}/cpp ${FRAME_APPS_DIR}/cpp)
target_compile_definitions(panel-test PRIVATE FRAMEEYEOSC_VERSION="${FRAMEEYEOSC_VERSION}")
target_compile_options(panel-test PRIVATE -Wall -Wextra)
target_link_libraries(panel-test PRIVATE PkgConfig::CAIRO PkgConfig::FREETYPE Threads::Threads)
add_custom_command(TARGET panel-test POST_BUILD COMMAND panel-test VERBATIM)
add_test(NAME panel COMMAND panel-test)

# Checking a typed target PC, the eye fit's failure texts (both languages) and that no text has an arrow or symbol as a
# character (icon markers instead): panel/build/text-test
add_executable(text-test tests/text_test.cpp src/host_entry.cpp src/fit_text.cpp src/i18n.cpp src/icons.cpp
  src/gaze_fit.cpp src/status.cpp src/json.cpp)
target_include_directories(text-test PRIVATE src)
target_compile_options(text-test PRIVATE -Wall -Wextra)
add_test(NAME text COMMAND text-test)

# Reading the version history from CHANGELOG.md / CHANGELOG.ja.md (both formats, first sentences, markdown, the
# English fallback): panel/build/changelog-test
add_executable(changelog-test tests/changelog_test.cpp src/changelog.cpp)
target_include_directories(changelog-test PRIVATE src)
target_compile_options(changelog-test PRIVATE -Wall -Wextra)
add_test(NAME changelog COMMAND changelog-test)

# The eye cameras tab (eyecam-rec): its status file, the setup checklist, when the tab and the full-view light show,
# the step texts, the setup's Konsole command lines, and the control socket against a stand-in recorder in /tmp:
# panel/build/eyecam-test
add_executable(eyecam-test tests/eyecam_test.cpp src/eyecam.cpp src/i18n.cpp src/json.cpp src/setup_tools.cpp
  src/recorder.cpp)
target_include_directories(eyecam-test PRIVATE src)
# (eyecam's own protocol files, read as the panel reads the installed copies)
target_compile_definitions(eyecam-test PRIVATE EYECAM_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/../tools/eyecam")
target_compile_options(eyecam-test PRIVATE -Wall -Wextra)
target_link_libraries(eyecam-test PRIVATE Threads::Threads)
add_test(NAME eyecam COMMAND eyecam-test)

# "Help train the AI" (contrib.{h,cpp}: the steps and their sizes against eyecam's protocol files, info.txt, following a
# step's recording and the re-wear in eyecam-rec's status, the screens, the tar headers, and on folders in $TMPDIR
# making, moving into, packing (unpacked again with tar and zstd) and deleting a contribution, and a whole session):
# panel/build/contrib-test
add_executable(contrib-test tests/contrib_test.cpp src/contrib.cpp src/eyecam.cpp src/i18n.cpp src/json.cpp
  src/setup_tools.cpp src/recorder.cpp)
target_include_directories(contrib-test PRIVATE src)
target_compile_definitions(contrib-test PRIVATE EYECAM_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/../tools/eyecam")
target_compile_options(contrib-test PRIVATE -Wall -Wextra)
target_link_libraries(contrib-test PRIVATE Threads::Threads)
add_test(NAME contrib COMMAND contrib-test)

# "Saved data" (stored.{h,cpp}: which files are an eye log's, counting and deleting them in a folder under $TMPDIR, never
# the one being recorded or one written to just now, nothing else in the folder; following eyecam-rec's deletes in its
# status): panel/build/stored-test
add_executable(stored-test tests/stored_test.cpp src/stored.cpp src/eyecam.cpp src/i18n.cpp src/json.cpp
  src/setup_tools.cpp src/recorder.cpp)
target_include_directories(stored-test PRIVATE src)
target_compile_options(stored-test PRIVATE -Wall -Wextra)
target_link_libraries(stored-test PRIVATE Threads::Threads)
add_test(NAME stored COMMAND stored-test)

# The diagnostics page's texts and code (diag.{h,cpp}: the cards, the diagnostic code, SteamOS's version, SHA-256),
# without cairo: panel/build/diag-test
add_executable(diag-test tests/diag_test.cpp src/diag.cpp src/eyecam.cpp src/i18n.cpp src/json.cpp src/status.cpp
  src/model.cpp src/config.cpp src/gaze_fit.cpp src/setup_tools.cpp src/recorder.cpp src/extras.cpp src/host_entry.cpp
  ${FRAME_UPDATER_DIR}/cpp/update_check.cpp)
target_include_directories(diag-test PRIVATE src ${FRAME_UPDATER_DIR}/cpp ${FRAME_APPS_DIR}/cpp)
target_compile_options(diag-test PRIVATE -Wall -Wextra)
target_link_libraries(diag-test PRIVATE Threads::Threads)
add_test(NAME diag COMMAND diag-test)

# The records of calibrations and eye fits (report.{h,cpp}: parsing the journal and Valve's log, the key lines, the
# files, keeping 10, report.txt, --report) and the remembered sub-tab (ui_state), with made-up logs in a folder under
# the current one: panel/build/report-test
add_executable(report-test tests/report_test.cpp src/report.cpp src/ui_state.cpp src/i18n.cpp src/icons.cpp
  src/json.cpp src/command.cpp)
target_include_directories(report-test PRIVATE src)
target_compile_options(report-test PRIVATE -Wall -Wextra)
target_link_libraries(report-test PRIVATE Threads::Threads)
add_test(NAME report COMMAND report-test)

# Reading a whole file with a size limit (file_io.h, used for status.json, config.json, the panel's state and
# eyecam-rec's files): panel/build/file-io-test
add_executable(file-io-test tests/file_io_test.cpp)
target_include_directories(file-io-test PRIVATE src)
target_compile_options(file-io-test PRIVATE -Wall -Wextra)
add_test(NAME file-io COMMAND file-io-test)
