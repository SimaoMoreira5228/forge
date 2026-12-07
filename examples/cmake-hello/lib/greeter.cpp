#include "greeter/greeter.hpp"

#ifndef GREETER_INTERNAL
#error "private definitions must reach the library itself"
#endif

namespace greeter {

std::string greet(const std::string& name) {
	return std::string(GREETING_PREFIX) + ", " + name + "!";
}

}
