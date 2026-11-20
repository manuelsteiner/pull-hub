# PULL UI component. On the device it is an ESP-IDF component pulled in by
# esp-idf-sys (see firmware/Cargo.toml). A host (Linux) build for headless
# rendering is added in a later step.
if(ESP_PLATFORM)
    idf_component_register(SRCS "src/ui.c" INCLUDE_DIRS "include")
endif()
