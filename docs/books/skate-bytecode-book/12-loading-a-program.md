## Loading a program

TODO: What happens before anything runs: the program comes from source or from a `.sk8r` (`skate build`), whose header is checked for the build that wrote it; it is verified, every native it calls is looked up, top-level constants are computed once and frozen, and each worker thread's session turns them back into values when it first reads them.
