# Keep the C++ decoder on the same release CRT as the Rust executable.
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded" CACHE STRING "Static MSVC CRT")
