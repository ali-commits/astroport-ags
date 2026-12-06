#include "streaming/transport.h"

#include <algorithm>
#include <cerrno>
#include <chrono>
#include <cstdio>
#include <cstring>
#if defined(__linux__)
#include <poll.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>
#endif
namespace Streaming {
#if defined(__linux__)
bool SameUser(int socket) {
	ucred     peer {};
	socklen_t size = sizeof(peer);
	return getsockopt(socket, SOL_SOCKET, SO_PEERCRED, &peer, &size) == 0 && size == sizeof(peer) &&
	       peer.uid == geteuid();
}
ReceiveResult ReceivePacket(int socket, Json& packet) {
	char bytes[PacketLimit];
	iovec iov {bytes, sizeof(bytes)};
	msghdr message {};
	message.msg_iov = &iov;
	message.msg_iovlen = 1;
	const auto count = recvmsg(socket, &message, MSG_DONTWAIT);
	if (count < 0)
		return errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR ? ReceiveResult::Again
		                                                                 : ReceiveResult::Closed;
	// With no control buffer, Linux closes any received descriptors.
	if (message.msg_flags & (MSG_TRUNC | MSG_CTRUNC)) return ReceiveResult::Invalid;
	if (count == 0) return ReceiveResult::Closed;
	packet = Json::parse(bytes, bytes + count, nullptr, false);
	return packet.is_object() ? ReceiveResult::Packet : ReceiveResult::Invalid;
}
bool SendPacket(int socket, const Json& packet) {
	if (!packet.is_object()) return false;
	const std::string data = packet.dump();
	return data.size() <= PacketLimit &&
	       send(socket, data.data(), data.size(), MSG_DONTWAIT | MSG_NOSIGNAL) ==
	           static_cast<ssize_t>(data.size());
}
static int Connect(const std::string& path) {
	if (path.empty() || path.size() >= sizeof(sockaddr_un::sun_path) ||
	    path.find('\0') != std::string::npos) return -1;
	const auto slash = path.rfind('/');
	if (slash == std::string::npos) return -1;
	struct stat status {};
	if (lstat(path.c_str(), &status) != 0 || !S_ISSOCK(status.st_mode) ||
	    status.st_uid != geteuid() || (status.st_mode & 077) != 0)
		return -1;
	if (lstat(path.substr(0, slash).c_str(), &status) != 0 || !S_ISDIR(status.st_mode) ||
	    status.st_uid != geteuid() || (status.st_mode & 077) != 0)
		return -1;
	int fd = socket(AF_UNIX, SOCK_SEQPACKET | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
	if (fd < 0) return -1;
	sockaddr_un address {};
	address.sun_family = AF_UNIX;
	std::memcpy(address.sun_path, path.c_str(), path.size() + 1);
	if (connect(fd, reinterpret_cast<sockaddr*>(&address), sizeof(address)) != 0 || !SameUser(fd)) {
		close(fd);
		return -1;
	}
	return fd;
}
#else
bool SameUser(int) {
	return false;
}
ReceiveResult ReceivePacket(int, Json&) {
	return ReceiveResult::Closed;
}
bool SendPacket(int, const Json&) {
	return false;
}
#endif
Transport::Transport(std::string path, MetricsHooks metrics, SettingsHook settings)
    : m_path(std::move(path)), m_metrics(std::move(metrics)), m_settings(std::move(settings)),
      m_worker([this](std::stop_token stop) { Run(stop); }) {}

Transport::~Transport() {
	m_worker.request_stop();
	m_worker.join();
}

void Transport::Run(std::stop_token stop) {
#if defined(__linux__)
	int socket = -1;
	uint64_t last_apply_id = 0;
	bool welcomed = false, hello_sent = false;
	auto retry = std::chrono::steady_clock::now();
	MetricsSubscription subscription;
	MetricsPacer metrics_pacer;
	UnknownTypeLog unknown_types;
	bool logged_early_apply = false, logged_bad_apply_id = false;
	const auto version_matches = [](const Json& p) {
		const auto version = p.find("version");
		return version != p.end() && version->is_number_integer() && *version == ProtocolVersion;
	};
	const auto set_subscription = [&](const MetricsSubscription& next) {
		const bool changed = next.keys != subscription.keys;
		subscription = next;
		if (changed && m_metrics.subscribed) m_metrics.subscribed(subscription.keys);
	};
	const auto disconnect = [&] {
		if (socket >= 0) close(socket);
		socket = -1;
		welcomed = hello_sent = false;
		last_apply_id = 0;
		m_attached = false;
		set_subscription({});
		metrics_pacer.Reset();
		retry = std::chrono::steady_clock::now() + std::chrono::seconds(1);
	};

	while (!stop.stop_requested()) {
		const auto now = std::chrono::steady_clock::now();
		if (socket < 0) {
			if (now >= retry) {
				socket = Connect(m_path);
				retry = now + std::chrono::seconds(1);
			}
			if (socket < 0) {
				std::this_thread::sleep_for(std::chrono::milliseconds(10));
				continue;
			}
		}
		pollfd poller {socket, POLLIN, 0};
		if ((poll(&poller, 1, 2) < 0 && errno != EINTR) ||
		    (poller.revents & (POLLERR | POLLHUP | POLLNVAL))) {
			disconnect();
			continue;
		}
		bool invalid = false;
		for (size_t count = 0; count < 32; count++) {
			Json p;
			const auto result = ReceivePacket(socket, p);
			if (result == ReceiveResult::Again) break;
			const auto type_field = p.find("type");
			if (result != ReceiveResult::Packet || type_field == p.end() || !type_field->is_string()) {
				invalid = true;
				break;
			}
			const auto& type = type_field->get_ref<const std::string&>();
			if (type == "settings.apply" && !m_attached) {
				if (!logged_early_apply) {
					std::fprintf(stderr, "AGS session: ignoring settings.apply before accepted\n");
					logged_early_apply = true;
				}
				continue;
			}
			if (!welcomed) {
				if (type != "welcome" || !version_matches(p)) {
					invalid = true;
					break;
				}
				welcomed = true;
				continue;
			}
			if (type == "accepted") {
				if (!hello_sent || m_attached || !version_matches(p) ||
				    !p.contains("frames") || p["frames"] != false) {
					invalid = true;
					break;
				}
				m_attached = true;
			} else if (type == "error" || type == "welcome") {
				invalid = true;
				break;
			} else if (type == "metrics.subscribe") {
				MetricsSubscription next;
				if (ParseMetricsSubscribe(p, next)) {
					set_subscription(next);
				} else if (unknown_types.First("metrics.subscribe(malformed)")) {
					std::fprintf(stderr, "AGS session: ignoring malformed metrics.subscribe\n");
				}
			} else if (type == "settings.apply") {
				const auto id = p.find("id");
				if (id == p.end() || !id->is_number_unsigned() || id->get<uint64_t>() <= last_apply_id) {
					if (!logged_bad_apply_id) {
						std::fprintf(stderr, "AGS session: ignoring invalid settings.apply id\n");
						logged_bad_apply_id = true;
					}
					continue;
				}
				last_apply_id = id->get<uint64_t>();
				if (!m_settings) continue;
				const auto old_fps = ReadLiveOutput().fps;
				const auto reply = m_settings(p);
				if (!SendPacket(socket, reply)) {
					invalid = true;
					break;
				}
				const auto applied = reply.find("applied");
				if (applied != reply.end() && applied->is_object() &&
				    (applied->contains("display.resolution") ||
				     (applied->contains("display.fps") && (*applied)["display.fps"] != old_fps))) {
					const auto output = ReadLiveOutput();
					if (!SendPacket(socket, {{"type", "output"},
					                         {"width", std::clamp(output.width, 2u, 8192u)},
					                         {"height", std::clamp(output.height, 2u, 8192u)},
					                         {"fps", std::clamp(output.fps, 1u, 360u)}})) {
						invalid = true;
						break;
					}
				}
			} else if (type == "session.state") {
				const auto state = p.find("state");
				if (state != p.end() && (*state == "paused" || *state == "resumed"))
					std::fprintf(stderr, "AGS session: %s\n", state->get_ref<const std::string&>().c_str());
			} else if (!IsKnownPacketType(type) && unknown_types.First(type)) {
				const bool printable = std::all_of(type.begin(), type.end(),
				    [](unsigned char c) { return c >= 0x20 && c < 0x7f; });
				std::fprintf(stderr, "AGS session: ignoring unknown packet type \"%.40s\"\n",
				             printable ? type.c_str() : "<non-printable>");
			}
		}
		if (invalid) {
			disconnect();
			continue;
		}
		if (welcomed && !hello_sent) {
			hello_sent = SendPacket(socket, {{"type", "hello"}, {"version", ProtocolVersion},
			                                 {"frames", false}});
		}
		if (m_attached && subscription.keys != 0 && m_metrics.sample &&
		    metrics_pacer.Due(now, subscription.interval_ms)) {
			metrics_pacer.Attempted(now);
			if (const auto message = BuildMetricsMessage(
			        subscription.keys, m_metrics.sample(subscription.keys), MonotonicMs()))
				SendPacket(socket, *message);
		}
	}
	disconnect();
#else
	(void)stop;
#endif
}
} // namespace Streaming
