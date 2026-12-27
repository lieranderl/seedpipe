/* Linked into the static server with -Wl,--wrap=getaddrinfo.
 *
 * musl asks for a name's IPv4 and IPv6 addresses together and fails, after five
 * seconds, unless the name server answers both. A TV's name server can answer
 * the first and give an error for the second. So ask for IPv4 alone first; only
 * a name without one is asked for as usual. */
#include <netdb.h>
#include <stddef.h>

int __real_getaddrinfo(const char *, const char *, const struct addrinfo *, struct addrinfo **);

int __wrap_getaddrinfo(const char *host, const char *port, const struct addrinfo *hints, struct addrinfo **found)
{
	struct addrinfo ipv4 = { 0 };

	if (hints)
		ipv4 = *hints;
	if (host && ipv4.ai_family == AF_UNSPEC) {
		ipv4.ai_family = AF_INET;
		if (!__real_getaddrinfo(host, port, &ipv4, found))
			return 0;
	}
	return __real_getaddrinfo(host, port, hints, found);
}
