add_library(greeter STATIC greeter.cpp)
target_include_directories(greeter PUBLIC include)
target_compile_definitions(greeter PUBLIC GREETING_PREFIX="Hello" PRIVATE GREETER_INTERNAL=1)
