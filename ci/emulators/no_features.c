/* Tells the library that this CPU can do nothing but the basics. The C library's own function does the same with other results. */
unsigned long getauxval(unsigned long what);
unsigned long getauxval(unsigned long what)
{
	(void)what;
	return 0;
}
