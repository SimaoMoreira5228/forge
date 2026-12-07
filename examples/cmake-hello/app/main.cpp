#include <iostream>

#include "greeter/greeter.hpp"

#ifdef GREETER_INTERNAL
#error "private definitions must not leak into dependents"
#endif

int main() {
	std::cout << greeter::greet("cmake") << "\n";
	return 0;
}
