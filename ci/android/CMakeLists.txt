# Uses the library out of an Android package. test.sh says how.
cmake_minimum_required(VERSION 3.22)
project(test C)
find_package(zmash REQUIRED CONFIG)
foreach(test capi portable)
	foreach(kind zmash zmash_static)
		add_executable(${test}-${kind} ${CMAKE_CURRENT_SOURCE_DIR}/../../tests/${test}.c)
		target_link_libraries(${test}-${kind} zmash::${kind})
	endforeach()
	# Linux can run these: Android's C library is in them, too.
	target_link_options(${test}-zmash_static PRIVATE -static)
endforeach()
