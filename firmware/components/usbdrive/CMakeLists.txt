idf_component_register(SRCS "usbdrive.c"
                       INCLUDE_DIRS "include"
                       PRIV_REQUIRES usb sdmmc hal soc esp_timer freertos heap)

# TinyUSB looks for its settings, `tusb_config.h`, in here.
idf_component_get_property(tusb_lib espressif__tinyusb COMPONENT_LIB)
target_include_directories(${tusb_lib} PUBLIC "${CMAKE_CURRENT_LIST_DIR}/include")
target_link_libraries(${COMPONENT_LIB} PRIVATE ${tusb_lib})
