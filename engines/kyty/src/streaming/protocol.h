#pragma once

#include <cstddef>
#include <nlohmann/json.hpp>
#include <string>
#include <string_view>
#include <vector>

namespace Streaming {
constexpr int    ProtocolVersion = 2;
constexpr size_t PacketLimit      = 8192;
using Json = nlohmann::json;

// Packet types this emulator understands.
// Any other type from the host is ignored instead of dropping the connection.
[[nodiscard]] inline bool IsKnownPacketType(std::string_view type) noexcept {
	for (const auto known: {"welcome", "accepted", "error",
	                        "metrics.subscribe", "settings.apply", "session.state"})
		if (type == known) return true;
	return false;
}
// Remembers which unknown packet types were already reported, so each is logged once.
class UnknownTypeLog {
public:
	// True the first time `type` is seen. Past a small cap of distinct types nothing is reported.
	[[nodiscard]] bool First(std::string_view type) {
		for (const auto& seen: m_seen)
			if (seen == type) return false;
		if (m_seen.size() >= 16) return false;
		m_seen.emplace_back(type);
		return true;
	}

private:
	std::vector<std::string> m_seen;
};
} // namespace Streaming
