package main

import "golang.org/x/sys/unix"

const getTermios, setTermios, baudFlag = unix.TIOCGETA, unix.TIOCSETA, 0
