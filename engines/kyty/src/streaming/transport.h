#pragma once
#include "streaming/metrics.h"

#include <atomic>
#include <cstdint>
#include <functional>
#include <string>
#include <thread>

namespace Streaming {
enum class ReceiveResult { Packet, Again, Closed, Invalid };
ReceiveResult ReceivePacket(int socket, Json& packet);
bool          SameUser(int socket);
bool          SendPacket(int socket, const Json& packet);
struct OutputState {
	uint32_t width, height, fps;
};
OutputState ReadLiveOutput();

class Transport {
public:
	using SettingsHook = std::function<Json(const Json& apply)>;

	Transport(std::string path, MetricsHooks metrics, SettingsHook settings);
	~Transport();
	bool Attached() const { return m_attached.load(std::memory_order_acquire); }

private:
	void Run(std::stop_token stop);

	std::string       m_path;
	MetricsHooks      m_metrics;
	SettingsHook      m_settings;
	std::atomic<bool> m_attached {false};
	std::jthread      m_worker;
};
} // namespace Streaming
