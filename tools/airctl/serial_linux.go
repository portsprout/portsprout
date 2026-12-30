package main

import "golang.org/x/sys/unix"

// Linux keeps the speed in Cflag, and speed 0 would drop DTR. USB ignores the rate.
const getTermios, setTermios, baudFlag = unix.TCGETS, unix.TCSETS, unix.B115200
