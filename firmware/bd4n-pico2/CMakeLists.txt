# SPDX-License-Identifier: GPL-3.0-only
cmake_minimum_required(VERSION 3.20)

set(PICO_BOARD pico2 CACHE STRING "Pico board")
if(NOT PICO_BOARD STREQUAL "pico2")
    message(FATAL_ERROR "The BD4N pin map targets Raspberry Pi Pico 2")
endif()

if(NOT PICO_SDK_PATH)
    set(PICO_SDK_PATH "$ENV{PICO_SDK_PATH}")
endif()
if(NOT EXISTS "${PICO_SDK_PATH}/external/pico_sdk_import.cmake")
    message(FATAL_ERROR "Set PICO_SDK_PATH to a local Raspberry Pi Pico SDK 2.2.0 checkout")
endif()
include("${PICO_SDK_PATH}/external/pico_sdk_import.cmake")

project(bd4n_pico2 C CXX ASM)
if(NOT PICO_SDK_VERSION_STRING STREQUAL "2.2.0")
    message(FATAL_ERROR "This firmware build is pinned to Raspberry Pi Pico SDK 2.2.0")
endif()
pico_sdk_init()

# Require a local tool so UF2 packaging never fetches it during the build.
find_package(picotool 2.2.0 REQUIRED CONFIG NO_CMAKE_FIND_ROOT_PATH)

add_executable(bd4n_pico2 pico_main.c monitor.c)
target_compile_features(bd4n_pico2 PRIVATE c_std_11)
target_link_libraries(bd4n_pico2 PRIVATE
    pico_stdlib hardware_adc hardware_gpio hardware_i2c hardware_irq hardware_sync hardware_watchdog)
pico_enable_stdio_uart(bd4n_pico2 0)
pico_enable_stdio_usb(bd4n_pico2 0)
pico_add_extra_outputs(bd4n_pico2)
