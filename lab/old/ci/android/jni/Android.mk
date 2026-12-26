# The same as CMakeLists.txt, for ndk-build
LOCAL_PATH := $(call my-dir)/../../../tests

define program
include $(CLEAR_VARS)
LOCAL_MODULE := $(1)-$(2)
LOCAL_SRC_FILES := $(1).c
LOCAL_$(3)_LIBRARIES := $(2)
LOCAL_LDFLAGS := $(4)
include $(BUILD_EXECUTABLE)
endef
$(foreach test,capi portable,$(eval $(call program,$(test),zmash,SHARED,)))
$(foreach test,capi portable,$(eval $(call program,$(test),zmash_static,STATIC,-static)))

$(call import-module,zmash)
