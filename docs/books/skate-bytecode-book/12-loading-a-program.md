## Loading a program

TODO: What happens before anything runs: the program comes from source or from a `.sk8r` (`skate build`), whose header is checked for the build that wrote it. The program is verified, every native it calls is looked up, and top-level constants are computed once and frozen. Each worker thread's session turns the constants back into values when it first reads them.
