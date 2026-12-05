// Unit tests of the launcher's portable core (no Windows headers): manifest parsing and the install plan, path
// safety, the mod folder and its marker, the D2RLoader version check, D2R detection parsers and the build check, the
// 7z decoder, TOML edits, the SVG path reader for the window's icons.
// Built and run by CI on Linux (g++) and locally with MSVC: cmake -S launcher/tests -B build/launcher-tests.
#include "../src/core/detect.h"
#include "../src/core/json.h"
#include "../src/core/loaderpkg.h"
#include "../src/core/manifest.h"
#include "../src/core/paths.h"
#include "../src/core/sevenzip.h"
#include "../src/core/sha256.h"
#include "../src/core/svgpath.h"
#include "../src/core/zip.h"

#include <algorithm>
#include <cctype>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <sstream>
#include <map>
#include <string>
#include <vector>

namespace {
int failures = 0, checks = 0;
void Check(bool ok, const char* what) {
	++checks;
	if (!ok) {
		++failures;
		std::printf("FAIL: %s\n", what);
	}
}

const std::string H1(64, 'a'), H2(64, 'b'), H3(64, 'c'), H4(64, 'd');

std::string ManifestText(const std::string& files, const std::string& extra = "") {
	return R"({"schemaVersion": 2, "name": "mxl2012", "version": "0.70.0", "pluginVersion": "0.70.0", "complete": true,
	  "d2r": {"build": "93847", "version": "3.3.0", "imageTimestamp": "0x6ab3782c"},
	  "d2rloader": {"version": "1.3.1-beta", "url": "https://files.wyrd.games/mxl2012/launcher/d2rloader/D2RLoader-1.3.1-beta.zip", "size": 47652455,
	                "sha256": "9286C6B5BFF7F1043658411DBEA305FAA9698B6A455E6441668FC6D02C22AAD7", "signerThumbprint": "8001082E968FADAA58BF2F73EFA1810A11D0C28F"},
	  "launch": {"default_mod": "mxl2012", "launch_arguments": "-txt"}, "modFolder": "mxl2012", "saveFolder": "mxl2012/",
	  "archive": {"format": "7z", "name": "D2R-XL-2012-0.70.0.7z", "size": 100, "sha256": ")" + H1 + R"("}, "someFutureField": {"x": [1]},
	  "objectsBase": "objects/", "emptyDirs": ["d2rloader/patches"],
	  "files": [)" + files + "]" + extra + "}";
}
std::string Without(std::string text, const std::string& part) {
	size_t at = text.find(part);
	return at == std::string::npos ? text : text.erase(at, part.size());
}
std::string F(const std::string& path, const std::string& sha, int size = 10) {
	return R"({"path": ")" + path + R"(", "size": )" + std::to_string(size) + R"(, "sha256": ")" + sha + R"("})";
}

void TestSha256() {
	Check(mxl::Sha256Hex("", 0) == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "sha256 of nothing");
	Check(mxl::Sha256Hex("abc", 3) == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad", "sha256 abc");
	std::string m = "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
	Check(mxl::Sha256Hex(m.data(), m.size()) == "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1", "sha256 two blocks");
	std::string a(1000000, 'a');
	mxl::Sha256 s;
	for (size_t i = 0; i < a.size(); i += 333)  // odd chunk sizes across block borders
		s.Update(a.data() + i, std::min<size_t>(333, a.size() - i));
	Check(s.HexDigest() == "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0", "sha256 million a, chunked");
}

void TestJson() {
	mxl::Json j;
	std::string err;
	Check(mxl::Json::Parse(R"({"a": [1, 2.5, "x\u00e9\n"], "b": {"c": true, "d": null}, "e": -3})", j, err), "json parses");
	Check(j["a"].size() == 3 && j["a"][1].Num() == 2.5 && j["a"][2].Str() == "x\xc3\xa9\n", "json array and \\u escape");
	Check(j["b"]["c"].Bool() && j["b"]["d"].IsNull() && j["e"].Int() == -3, "json nested");
	Check(j["missing"]["deeper"].Str("fb") == "fb", "missing keys give the fallback");
	Check(!mxl::Json::Parse("{\"a\": 1,}", j, err), "trailing comma refused");
	Check(!mxl::Json::Parse("{\"a\": 1} x", j, err), "trailing data refused");
	mxl::Json o = mxl::Json::Object();
	o.Set("path", "a\"b\\c").Set("n", uint64_t(5000000000ull));
	mxl::Json back;
	Check(mxl::Json::Parse(o.Dump(), back, err) && back["path"].Str() == "a\"b\\c" && back["n"].Int() == 5000000000ll,
	      "json round trip with escapes and a large size");
}

void TestSafePath() {
	Check(mxl::SafeRelativePath("mxl2012.mpq/data/global/excel/skills.txt"), "normal path");
	Check(!mxl::SafeRelativePath("../x"), "parent refused");
	Check(!mxl::SafeRelativePath("a/../../x"), "inner parent refused");
	Check(!mxl::SafeRelativePath("/abs"), "absolute refused");
	Check(!mxl::SafeRelativePath("C:/x"), "drive refused");
	Check(!mxl::SafeRelativePath("a\\b"), "backslash refused");
	Check(!mxl::SafeRelativePath("a//b"), "empty segment refused");
	Check(!mxl::SafeRelativePath("a/./b"), "dot segment refused");
	Check(!mxl::SafeRelativePath("a/nul.txt"), "device name refused");
	Check(!mxl::SafeRelativePath("a/b "), "trailing space refused");
	Check(!mxl::SafeRelativePath("a/b?"), "wildcard refused");
	Check(!mxl::SafeRelativePath(""), "empty refused");
}

void TestManifest() {
	mxl::Manifest m;
	std::string err;
	Check(mxl::ParseManifest(ManifestText(F("a.txt", H1) + "," + F("d2rloader/config/d2rloader.toml", H2),
	                                      R"(, "preserve": ["d2rloader/config/d2rloader.toml"], "fileCount": 2, "totalSize": 20)"), m, err),
	      "manifest parses (release.md schemaVersion 2, unknown fields ignored)");
	Check(m.files.size() == 2 && m.d2rBuild == 93847 && m.modFolder == "mxl2012" && m.preserve.count("d2rloader/config/d2rloader.toml") &&
	          m.complete && m.imageTimestamp == 0x6ab3782cu && m.launchArguments == "-txt" && m.saveFolder == "mxl2012/" &&
	          m.archive.name == "D2R-XL-2012-0.70.0.7z" && m.archive.size == 100 && m.d2rloader.size == 47652455 &&
	          m.emptyDirs.size() == 1 && m.emptyDirs[0] == "d2rloader/patches" && m.objectsBase == "objects/" &&
	          m.d2rloader.sha256 == "9286c6b5bff7f1043658411dbea305faa9698b6a455e6441668fc6d02c22aad7",
	      "manifest fields");
	Check(!mxl::ParseManifest(ManifestText(F("a.txt", H1), R"(, "fileCount": 3)"), m, err), "fileCount mismatch refused");
	Check(!mxl::ParseManifest(ManifestText(F("a.txt", H1), R"(, "totalSize": 11)"), m, err), "totalSize mismatch refused");
	Check(!mxl::ParseManifest(ManifestText(F("../evil.dll", H1)), m, err), "manifest with an unsafe path refused");
	Check(!mxl::ParseManifest(ManifestText(F("a.txt", "xyz")), m, err), "manifest with a bad sha refused");
	Check(!mxl::ParseManifest(ManifestText(F("a.txt", H1) + "," + F("A.TXT", H2)), m, err), "case-insensitive duplicate refused");
	Check(!mxl::ParseManifest(ManifestText(""), m, err), "empty file list refused");
	// schema 1 (the zip) is too old, 3 too new; both refused, with what the caller needs for its message
	std::string v1 = ManifestText(F("a.txt", H1));
	v1.replace(v1.find(R"("schemaVersion": 2)"), 18, R"("schemaVersion": 1)");
	Check(!mxl::ParseManifest(v1, m, err) && m.schemaVersion == 1 && m.version == "0.70.0" && m.files.empty(),
	      "schemaVersion 1 (zip releases) refused");
	std::string v3 = ManifestText(F("a.txt", H1), R"(, "launcher": {"version": "0.9.0", "path": "launcher/0.9.0/D2R-XL-2012-Launcher.exe", "size": 5, "sha256": ")" + H3 + R"("})");
	v3.replace(v3.find(R"("schemaVersion": 2)"), 18, R"("schemaVersion": 3)");
	Check(!mxl::ParseManifest(v3, m, err) && m.schemaVersion == 3 && m.launcher.version == "0.9.0" && m.launcher.sha256 == H3,
	      "schemaVersion 3 refused, its launcher still offered");
	Check(!mxl::ParseManifest(R"({"schemaVersion": 3})", m, err) && m.schemaVersion == 3 && m.launcher.path.empty(), "bare future schema refused");
	std::string noObjects = ManifestText(F("a.txt", H1));
	noObjects.replace(noObjects.find(R"("objectsBase": "objects/", )"), 27, "");
	Check(!mxl::ParseManifest(noObjects, m, err), "manifest without objectsBase refused (small updates and Repair use the objects)");
	std::string dirs = ManifestText(F("a.txt", H1));
	dirs.replace(dirs.find("d2rloader/patches"), 17, "../x");
	Check(!mxl::ParseManifest(dirs, m, err) && err.find("emptyDirs") != std::string::npos, "unsafe emptyDirs refused");
	Check(!mxl::ParseManifest(R"({"schema": 1})", m, err), "old draft format refused");
	mxl::Manifest back;
	mxl::ParseManifest(ManifestText(F("a.txt", H1), R"(, "preserve": ["a.txt"])"), m, err);
	Check(mxl::ParseManifest(mxl::ManifestToJson(m).Dump(), back, err) && back.files.size() == 1 && back.files[0].sha256 == H1 &&
	          back.imageTimestamp == m.imageTimestamp && back.preserve.count("a.txt") && back.d2rBuild == 93847 && back.complete &&
	          back.emptyDirs == m.emptyDirs && back.archive.name == m.archive.name && back.archive.sha256 == H1,
	      "manifest round trip (state file)");
	mxl::Manifest noData;
	noData.complete = false;
	Check(!mxl::InstallableFromChannel(noData, "stable") && !mxl::InstallableFromChannel(noData, "") &&
	          mxl::InstallableFromChannel(noData, "test") && mxl::InstallableFromChannel(m, "stable"),
	      "a package without game data installs from the test channel only");
}

void TestHosting() {
	mxl::Manifest m;
	std::string err;
	std::string pub = R"(, "launcher": {"version": "0.2.0", "path": "launcher/0.2.0/D2R-XL-2012-Launcher.exe", "size": 5, "sha256": ")" + H3 + R"("})";
	std::string text = ManifestText(F("a.txt", H1) + "," + F("b/copy.txt", H1) + "," + F("c.txt", H2), pub);
	text.replace(text.find(R"("name": "D2R-XL-2012-0)"), 0, R"("path": "releases/0.70.0/D2R-XL-2012-0.70.0.7z", )");
	Check(mxl::ParseManifest(text, m, err), "published manifest parses");
	Check(m.objectsBase == "objects/" && m.archive.path == "releases/0.70.0/D2R-XL-2012-0.70.0.7z" && m.launcher.version == "0.2.0" &&
	          m.launcher.sha256 == H3 && m.launcher.size == 5,
	      "objectsBase, archive.path, launcher");
	mxl::Manifest back;
	Check(mxl::ParseManifest(mxl::ManifestToJson(m).Dump(), back, err) && back.objectsBase == "objects/" && back.archive.path == m.archive.path &&
	          back.launcher.path == m.launcher.path,
	      "published fields round trip");
	Check(!mxl::ParseManifest(Without(ManifestText(F("a.txt", H1), R"(, "objectsBase": "../x/")"), R"("objectsBase": "objects/", )"), m, err), "unsafe objectsBase refused");
	Check(!mxl::ParseManifest(Without(ManifestText(F("a.txt", H1), R"(, "objectsBase": "objects")"), R"("objectsBase": "objects/", )"), m, err), "objectsBase without '/' refused");
	Check(!mxl::ParseManifest(Without(ManifestText(F("a.txt", H1), R"(, "objectsBase": "https://evil/")"), R"("objectsBase": "objects/", )"), m, err), "absolute objectsBase refused");
	Check(mxl::ObjectPath("objects/", H2) == "objects/bb/" + H2, "object path");
	auto groups = mxl::GroupObjects({{"a.txt", 10, H1}, {"b/copy.txt", 10, H1}, {"c.txt", 7, H2}});
	Check(groups.size() == 2 && groups[0].sha256 == H1 && groups[0].paths.size() == 2 && groups[0].paths[1] == "b/copy.txt" &&
	          groups[1].size == 7 && groups[1].paths.size() == 1,
	      "same content is one download");

	mxl::Channel c;
	Check(mxl::ParseChannel(R"({"schemaVersion": 1, "version": "0.70.0", "manifest": "releases/0.70.0/release-manifest.json",
	    "manifestSha256": ")" + std::string(64, 'E') + R"(", "publishedAt": "2026-10-26T12:00:00Z", "later": 1})", c, err) &&
	          c.version == "0.70.0" && c.manifest == "releases/0.70.0/release-manifest.json" && c.manifestSha256 == std::string(64, 'e'),
	      "channel parses");
	Check(!mxl::ParseChannel(R"({"schemaVersion": 2, "version": "1", "manifest": "m.json", "manifestSha256": ")" + H1 + R"("})", c, err),
	      "unknown channel schemaVersion refused");
	Check(!mxl::ParseChannel(R"({"schemaVersion": 1, "version": "1", "manifest": "../m.json", "manifestSha256": ")" + H1 + R"("})", c, err),
	      "unsafe channel manifest path refused");
	Check(!mxl::ParseChannel(R"({"schemaVersion": 1, "version": "1", "manifest": "m.json"})", c, err), "channel without sha refused");
	Check(!mxl::ParseChannel("<html>sign in</html>", c, err), "a login page is not a channel");
	const std::string chUrl = "https://dl.wyrd.games/mxl2012/channels/stable.json";
	Check(mxl::ChannelReadError("stable", chUrl, 404, "") == "No release has been published on the stable channel yet.",
	      "channel 404: nothing published yet");
	Check(mxl::ChannelReadError("test", "file:///D:/site/channels/test.json", 404, "cannot open") ==
	          "No release has been published on the test channel yet.",
	      "missing channel file on a local site: nothing published yet");
	Check(mxl::ChannelReadError("stable", chUrl, 503, "") == "The download site answered 503 for " + chUrl, "other status: the site answered it");
	Check(mxl::ChannelReadError("stable", chUrl, 403, "") == "The download site answered 403 for " + chUrl, "403 is not 'not published'");
	std::string net = mxl::ChannelReadError("stable", chUrl, 0, "download x: The server name or address could not be resolved (12007)");
	Check(net.rfind("Cannot reach the download site (" + chUrl + "): ", 0) == 0 && net.find("(12007)") != std::string::npos,
	      "no answer: cannot reach, with the WinHTTP error");
	Check(mxl::ChannelReadError("stable", chUrl, 0, "") == "Cannot reach the download site (" + chUrl + ")", "no answer without error text");

	Check(mxl::SiteRoot("https://dl.wyrd.games/mxl2012") == "https://dl.wyrd.games/mxl2012/", "site root gets a '/'");
	Check(mxl::SiteRoot("http://127.0.0.1:8765/") == "http://127.0.0.1:8765/", "site root kept");
	const std::string bs(1, char(92));
	Check(mxl::SiteRoot("D:" + bs + "test site" + bs) == "file:///D:/test%20site/", "local folder becomes a file URL");
	Check(mxl::SiteRoot(bs + bs + "srv" + bs + "mxl2012") == "file://srv/mxl2012/", "UNC share becomes a file URL");
	Check(mxl::ResolveUrl(mxl::SiteRoot("http://h/mxl2012"), "objects/aa/x") == "http://h/mxl2012/objects/aa/x", "object URL under the root");

	// a saved site on a retired host name moves to wyrd.games; everything else stays as saved. The real table names its
	// hosts by SHA-256 (manifest.h); these cases use a stand-in table with example hosts.
	Check(mxl::RetiredSiteHosts.size() == 2 && mxl::RetiredSiteHosts[0].to == "files.wyrd.games" && mxl::RetiredSiteHosts[1].to == "dl.wyrd.games",
	      "retired hosts move to files / dl.wyrd.games");
	for (const auto& r : mxl::RetiredSiteHosts)
		Check(r.hostSha256.size() == 64 && r.hostSha256.find_first_not_of("0123456789abcdef") == std::string::npos, "retired host hash is sha256 hex");
	const std::vector<mxl::SiteMove> table = {{mxl::Sha256Hex("files.retired.example", 21), "files.wyrd.games"},
	                                          {mxl::Sha256Hex("dl.retired.example", 18), "dl.wyrd.games"}};
	auto moved = [&](const std::string& from, const std::string& to, const char* what) {
		std::string low = from;
		for (char& ch : low)
			ch = char(std::tolower(static_cast<unsigned char>(ch)));
		// the real table leaves the example hosts alone and agrees on everything else
		Check(mxl::MigrateRetiredSite(from, table) == to && mxl::MigrateRetiredSite(from) == (low.find("retired.example") == std::string::npos ? to : from), what);
	};
	moved("https://files.retired.example/mxl2012/", "https://files.wyrd.games/mxl2012/", "files host moves");
	moved("https://dl.retired.example/mxl2012/", "https://dl.wyrd.games/mxl2012/", "dl host moves");
	moved("https://files.retired.example/mxl2012", "https://files.wyrd.games/mxl2012", "no trailing '/' kept");
	moved("https://dl.retired.example/other/sub/", "https://dl.wyrd.games/other/sub/", "any path kept");
	moved("https://files.retired.example", "https://files.wyrd.games", "bare host moves");
	moved("HTTPS://Files.Retired.EXAMPLE/mxl2012/", "https://files.wyrd.games/mxl2012/", "scheme and host in any case");
	moved("https://DL.retired.example/MXL2012/", "https://dl.wyrd.games/MXL2012/", "path case kept");
	moved("https://files.retired.example?x", "https://files.wyrd.games?x", "query after the host kept");
	moved("https://files.wyrd.games/mxl2012/", "https://files.wyrd.games/mxl2012/", "new host unchanged");
	moved("https://git.retired.example/mxl2012/", "https://git.retired.example/mxl2012/", "other retired-domain host unchanged");
	moved("https://retired.example/mxl2012/", "https://retired.example/mxl2012/", "apex unchanged");
	moved("https://xfiles.retired.example/mxl2012/", "https://xfiles.retired.example/mxl2012/", "look-alike host unchanged");
	moved("https://files.retired.example.example.org/m/", "https://files.retired.example.example.org/m/", "suffix host unchanged");
	moved("https://files.retired.example:8443/mxl2012/", "https://files.retired.example:8443/mxl2012/", "explicit port unchanged");
	moved("http://files.retired.example/mxl2012/", "http://files.retired.example/mxl2012/", "http:// unchanged");
	moved("https://example.org/files.retired.example/", "https://example.org/files.retired.example/", "host only, not the path");
	moved("https:///mxl2012/", "https:///mxl2012/", "no host unchanged");
	moved("file:///D:/site/", "file:///D:/site/", "file URL unchanged");
	moved("D:" + bs + "test site" + bs, "D:" + bs + "test site" + bs, "folder unchanged");
	moved("http://127.0.0.1:8765/", "http://127.0.0.1:8765/", "local test server unchanged");
	moved("", "", "empty unchanged");
}

void TestPlan() {
	std::string err;
	mxl::Manifest next;
	mxl::ParseManifest(ManifestText(F("same.txt", H1) + "," + F("changed.txt", H2, 20) + "," + F("new.txt", H3, 30) + "," +
	                                F("d2rloader/config/d2rloader.toml", H2) + "," + F("missing.txt", H1, 5),
	                                R"(, "preserve": ["d2rloader/config/d2rloader.toml"])"),
	                   next, err);
	std::map<std::string, std::string> disk = {{"same.txt", H1}, {"changed.txt", H1}, {"gone.txt", H1},
	                                           {"d2rloader/config/d2rloader.toml", H4}, {"d2rloader/logs/x.log", H1},
	                                           {"d2rloader/config/d2rloader.toml.retail-backup", H1}, {"d2rloader/config/other.toml.retail-backup", H1},
	                                           {"d2rloader/crashes/c.dmp", H1}, {"stray/own.txt", H1},
	                                           {"d2rloader/plugins/mxl2012-core-off.txt", H1}, {"d2rloader/plugins/stray-off.txt", H1}};
	auto cur = [&](const std::string& p) { auto it = disk.find(p); return it == disk.end() ? std::string() : it->second; };
	auto local = [&] { std::vector<std::string> v; for (const auto& [k, _] : disk) v.push_back(k); return v; };
	mxl::InstallPlan plan = mxl::PlanInstall(next, local(), cur);
	auto has = [](const std::vector<mxl::ManifestFile>& v, const char* p) {
		for (const auto& f : v) if (f.path == p) return true;
		return false;
	};
	auto hasS = [](const std::vector<std::string>& v, const char* p) {
		for (const auto& f : v) if (f == p) return true;
		return false;
	};
	Check(!has(plan.fetch, "same.txt"), "unchanged file is not fetched");
	Check(has(plan.fetch, "changed.txt") && has(plan.fetch, "new.txt") && has(plan.fetch, "missing.txt"), "changed, new, missing fetched");
	Check(hasS(plan.preserved, "d2rloader/config/d2rloader.toml") && !has(plan.fetch, "d2rloader/config/d2rloader.toml"),
	      "existing preserve file never overwritten");
	Check(hasS(plan.remove, "gone.txt") && hasS(plan.remove, "stray/own.txt") && plan.remove.size() == 2,
	      "unlisted files removed, D2RLoader logs / crashes, the preserve file's .retail-backup (#512) and the player's "
	      "mxl2012-core-off.txt (#522) kept");
	Check(hasS(plan.foreign, "d2rloader/config/other.toml.retail-backup") && hasS(plan.foreign, "d2rloader/plugins/stray-off.txt") &&
	          plan.foreign.size() == 2,
	      "files under d2rloader/ that were never ours are the player's: kept");
	Check(plan.fetchBytes == 20 + 30 + 5, "fetch byte count");
	disk.clear();
	plan = mxl::PlanInstall(next, local(), cur);
	Check(plan.fetch.size() == next.files.size() && plan.remove.empty(), "fresh install fetches all, preserve file included");
	for (const auto& f : next.files) disk[f.path] = f.sha256;
	plan = mxl::PlanInstall(next, local(), cur);
	Check(plan.fetch.empty() && plan.remove.empty() && plan.preserved.empty(), "verified install: nothing to do");
}

// The player's report "have the update just replace files, not wipe out my plugins": under d2rloader/ an update removes
// only what a release of ours shipped.
void TestPlanPlayerPlugins() {
	std::string err;
	auto hasS = [](const std::vector<std::string>& v, const char* p) {
		for (const auto& f : v) if (f == p) return true;
		return false;
	};
	mxl::Manifest next;
	mxl::ParseManifest(ManifestText(F("data/a.txt", H1) + "," + F("d2rloader/plugins/mxl2012-core.dll", H1) + "," +
	                                F("d2rloader/plugins/newname.dll", H1) + "," + F("d2rloader/config/newname.toml", H1) + "," +
	                                F("d2rloader/config/legacy169.toml", H1),
	                                R"(, "preserve": ["d2rloader/config/legacy169.toml"])"),
	                   next, err);
	Check(err.empty(), "player-plugin manifest parses");
	auto cur = [](const std::map<std::string, std::string>& disk) {
		return [&disk](const std::string& p) { auto it = disk.find(p); return it == disk.end() ? std::string() : it->second; };
	};
	auto keys = [](const std::map<std::string, std::string>& disk) {
		std::vector<std::string> v;
		for (const auto& [k, _] : disk) v.push_back(k);
		return v;
	};

	// With the previous release's list: the player's plugin and its config survive, our renamed plugin (oldname.dll ->
	// newname.dll) and a dropped one are removed, the player's edit of our preserve config stays.
	std::map<std::string, std::string> disk = {
		{"data/a.txt", H1}, {"data/old.txt", H1}, {"d2rloader/plugins/mxl2012-core.dll", H2},
		{"d2rloader/plugins/oldname.dll", H1}, {"d2rloader/config/oldname.toml", H1}, {"d2rloader/plugins/dropped.dll", H1},
		{"d2rloader/plugins/MyPlugin.dll", H3}, {"d2rloader/config/MyPlugin.toml", H3}, {"d2rloader/patches/mine.json", H3},
		{"d2rloader/config/legacy169.toml", H4}};
	std::vector<std::string> previous = {"data/a.txt", "data/old.txt", "d2rloader/plugins/mxl2012-core.dll",
	                                     "d2rloader/plugins/OldName.dll", "d2rloader/config/oldname.toml",
	                                     "d2rloader/plugins/dropped.dll", "d2rloader/config/legacy169.toml"};
	mxl::InstallPlan plan = mxl::PlanInstall(next, keys(disk), cur(disk), previous);
	Check(hasS(plan.foreign, "d2rloader/plugins/MyPlugin.dll") && hasS(plan.foreign, "d2rloader/config/MyPlugin.toml") &&
	          hasS(plan.foreign, "d2rloader/patches/mine.json") && plan.foreign.size() == 3,
	      "the player's own plugin, its config and patch survive an update");
	Check(hasS(plan.remove, "d2rloader/plugins/oldname.dll") && hasS(plan.remove, "d2rloader/config/oldname.toml") &&
	          hasS(plan.remove, "d2rloader/plugins/dropped.dll") && hasS(plan.remove, "data/old.txt") && plan.remove.size() == 4,
	      "our renamed and dropped plugin files (case-blind) and a dropped data file are removed");
	Check(hasS(plan.preserved, "d2rloader/config/legacy169.toml"), "the player's edit of our plugin's config is kept");
	Check(plan.fetch.size() == 3, "changed core, new plugin and its config fetched");

	// An install from 0.1.21 without the list (manual 7z install, or a state from an older launcher): only our known
	// plugin names count as ours; a foreign DLL stays, outside d2rloader/ the folder is still mirrored.
	disk = {{"data/a.txt", H1}, {"data/old.txt", H1}, {"d2rloader/plugins/mxl2012-core.dll", H1},
	        {"d2rloader/plugins/invtabs.dll", H1}, {"d2rloader/config/invtabs.toml", H1}, {"d2rloader/plugins/drawcap.dll", H1},
	        {"d2rloader/plugins/legacy169.dll", H1}, {"d2rloader/config/legacy169.toml", H1},
	        {"d2rloader/plugins/d2rl-buff-panel.dll", H1}, {"d2rloader/plugins/d2rl-buff-panel.mpq", H1},
	        {"d2rloader/plugins/D2RL-Charm-Inv.dll", H1}, {"d2rloader/plugins/Controller QOL Updates.dll", H1},
	        {"d2rloader/plugins/mxl2012-core-dev.dll", H1}, {"d2rloader/plugins/SomeoneElse.dll", H2},
	        {"d2rloader/config/SomeoneElse.toml", H2}, {"d2rloader/plugins/mxl2012-core.dll.bak", H2}};
	plan = mxl::PlanInstall(next, keys(disk), cur(disk));
	Check(hasS(plan.foreign, "d2rloader/plugins/SomeoneElse.dll") && hasS(plan.foreign, "d2rloader/config/SomeoneElse.toml") &&
	          hasS(plan.foreign, "d2rloader/plugins/mxl2012-core.dll.bak") && plan.foreign.size() == 3,
	      "no list (0.1.21 layout): the foreign DLL and its config are kept");
	Check(hasS(plan.remove, "d2rloader/plugins/invtabs.dll") && hasS(plan.remove, "d2rloader/config/invtabs.toml") &&
	          hasS(plan.remove, "d2rloader/plugins/drawcap.dll") && hasS(plan.remove, "d2rloader/plugins/legacy169.dll") &&
	          hasS(plan.remove, "d2rloader/plugins/d2rl-buff-panel.dll") && hasS(plan.remove, "d2rloader/plugins/d2rl-buff-panel.mpq") &&
	          hasS(plan.remove, "d2rloader/plugins/D2RL-Charm-Inv.dll") &&
	          hasS(plan.remove, "d2rloader/plugins/Controller QOL Updates.dll") &&
	          hasS(plan.remove, "d2rloader/plugins/mxl2012-core-dev.dll") && hasS(plan.remove, "data/old.txt") &&
	          plan.remove.size() == 10,
	      "no list: our known plugins the release no longer has are removed");
	Check(mxl::KnownBundledFile("d2rloader/plugins/mxl2012-core.dll") && !mxl::KnownBundledFile("d2rloader/plugins/mxl2012-core.toml") &&
	          !mxl::KnownBundledFile("d2rloader/plugins/x/mxl2012-core.dll") && !mxl::PlayerPluginArea("data/d2rloader/x") &&
	          mxl::PlayerPluginArea("D2RLoader/plugins/x.dll"),
	      "known names and the d2rloader/ area");
	Check(mxl::KnownBundledFile("d2rloader/plugins/d2rl-celestialrayone-damage-overflow-fix.dll") &&
	          mxl::KnownBundledFile("d2rloader/plugins/D2RL-Enemy-Health-Bars-source.zip") &&
	          mxl::KnownBundledFile("d2rloader/plugins/ruffneckk-floating-damage-font.ttf") &&
	          mxl::KnownBundledFile("d2rloader/config/ruffneckk-floating-damage.toml") &&
	          mxl::KnownBundledFile("d2rloader/config/enemy-health-bars.toml") &&
	          !mxl::KnownBundledFile("d2rloader/config/enemy-health-bars-visibility.toml"),
	      "Damage Overflow Fix, Enemy Health Bars and Floating Damage files and configs are ours (other names are not)");
}

void TestVersions() {
	Check(mxl::CompareVersions("1.2.10", "1.2.9") > 0, "1.2.10 > 1.2.9");
	Check(mxl::CompareVersions("v0.70.0", "0.70.0") == 0, "leading v");
	Check(mxl::CompareVersions("1.3.1", "1.3.1-beta") > 0, "release > beta");
	Check(mxl::CompareVersions("1.3", "1.3.0") == 0, "missing parts are 0");
	Check(mxl::ResolveUrl("https://github.com/o/r/releases/latest/download/mxl2012-manifest.json", "D2R-XL-2012-0.70.0.zip") ==
	          "https://github.com/o/r/releases/latest/download/D2R-XL-2012-0.70.0.zip", "relative url");
	Check(mxl::ResolveUrl("file:///C:/feed/manifest.json", "x.zip") == "file:///C:/feed/x.zip", "relative file url");
	Check(mxl::ResolveUrl("http://127.0.0.1:8000/a/m.json", "/b/x.zip") == "http://127.0.0.1:8000/b/x.zip", "host-relative url");
	Check(mxl::ResolveUrl("https://a/m.json", "https://b/x.zip") == "https://b/x.zip", "absolute url");
}

void TestDetect() {
	std::string info =
		"Branch!STRING:0|Active!DEC:1|Build Key!HEX:16|Version!STRING:0|Product!STRING:0\r\n"
		"eu|0|aaaa|3.3.90000|osi\r\n"
		"us|1|623f|3.3.93847|osi\r\n";
	Check(mxl::BuildInfoVersion(info) == "3.3.93847", ".build.info active row");
	Check(mxl::BuildInfoVersion("Version!STRING:0\n") == "", ".build.info without rows");
	Check(mxl::BuildInfoVersion("garbage") == "", "no Version column");
	std::string real =
		"Branch!STRING:0|Active!DEC:1|Build Key!HEX:16|CDN Key!HEX:16|Install Key!HEX:16|IM Size!DEC:4|CDN Path!STRING:0|CDN Hosts!STRING:0|"
		"CDN Servers!STRING:0|Tags!STRING:0|Armadillo!STRING:0|Last Activated!STRING:0|Version!STRING:0|KeyRing!HEX:16|Product!STRING:0\n"
		"us|1|623f7a1f73eabb08ccb2b2046e3f9164|a10f39cd385730caa4ab1909c888a845|||tpr/osi|level3.blizzard.com us.cdn.blizzard.com|"
		"http://level3.blizzard.com/?maxhosts=5|Windows US? acct-USA? geoip-JP? enUS speech?:Windows US? acct-USA? geoip-JP? enUS text?|||3.3.93847||\n";
	Check(mxl::BuildInfoVersion(real) == "3.3.93847", "real .build.info of build 93847");
	Check(mxl::BuildNumber("3.3.93847") == 93847 && mxl::BuildNumber("1.0.0.93847") == 93847 && mxl::BuildNumber("") == 0, "build numbers");

	// The game's version and build are read and shown, never compared: no version blocks Install or Play.
	Check(mxl::GameVersion("3.3.93847") == "3.3" && mxl::GameVersion("3.3.0") == "3.3" && mxl::GameVersion("1.0.0.93847") == "1.0" &&
	          mxl::GameVersion("").empty() && mxl::GameVersion("93847").empty(), "game version is major.minor");
	auto neutral = [](const mxl::GameInfo& g) {  // a plain line: no requirement, no advice to wait or to update
		return g.message.find("needs") == std::string::npos && g.message.find("Wait") == std::string::npos &&
		       g.message.find("Update") == std::string::npos;
	};
	auto base = mxl::DescribeGame("3.3.93847", "3.3.93847");
	Check(base.known && base.version == "3.3" && base.build == 93847 && base.message == "D2R 3.3 (build 93847)", "3.3.93847 is described");
	auto steam = mxl::DescribeGame("", "3.3.94995");  // Steam: no .build.info, another 3.3 build (bugs.md #41)
	Check(steam.known && steam.build == 94995 && neutral(steam), "Steam's 3.3 build is described (exe version alone)");
	auto newer = mxl::DescribeGame("3.4.95032", "3.3.93847");
	Check(newer.known && newer.version == "3.4" && newer.build == 95032 && newer.message == "D2R 3.4 (build 95032)" && neutral(newer),
	      "3.4: a plain information line (.build.info is preferred)");
	Check(mxl::DescribeGame("3.2.91000", "").known && neutral(mxl::DescribeGame("3.2.91000", "")), "an older version: information only");
	Check(mxl::DescribeGame("3.10.1", "").version == "3.10" && neutral(mxl::DescribeGame("3.10.1", "")), "3.10: information only");
	Check(!mxl::DescribeGame("", "").known && mxl::DescribeGame("", "").message.find("Cannot read") != std::string::npos, "unknown version");

	std::string vdf = R"("libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
		"apps" { "228980" "340606523" }
	}
	"1"
	{
		"path"		"E:\\SteamLibrary"   // a second library
	}
})";
	auto libs = mxl::SteamLibraryPaths(vdf);
	Check(libs.size() == 2 && libs[0] == "C:\\Program Files (x86)\\Steam" && libs[1] == "E:\\SteamLibrary", "steam library paths");
	std::string acf = R"("AppState"
{
	"appid"		"2536520"
	"name"		"Diablo II: Resurrected"
	"installdir"		"Diablo II Resurrected"
	"UserConfig" { "name" "other" }
})";
	Check(mxl::AcfValue(acf, "installdir") == "Diablo II Resurrected" && mxl::AcfValue(acf, "name") == "Diablo II: Resurrected",
	      "acf top-level values (not the nested name)");
	Check(mxl::AcfIsD2R(acf), "acf names D2R");
	Check(!mxl::AcfIsD2R(R"("AppState" { "name" "Diablo IV" "installdir" "Diablo IV" })"), "Diablo IV is not D2R");
}

// docs/launcher.md "Where it writes": only <D2R>\mods\<modFolder>, proven ours by the marker.
void TestPaths() {
	const std::string bs(1, char(92));
	const std::string d2r = "C:" + bs + "Program Files (x86)" + bs + "Diablo II Resurrected";
	Check(mxl::ModTargetDir(d2r, "mxl2012") == d2r + bs + "mods" + bs + "mxl2012", "mod folder <D2R>\\mods\\mxl2012");
	Check(mxl::ModTargetDir(d2r + bs, "mxl2012") == d2r + bs + "mods" + bs + "mxl2012", "trailing separator");
	for (const char* bad : {"", ".", "..", "../x", "a/b", "a\\b", "C:", "CON", "x ", "x.", "mxl2012/.."})
		Check(!mxl::SafeModFolderName(bad) && mxl::ModTargetDir(d2r, bad).empty(), bad);
	Check(mxl::SafeModFolderName("mxl2012") && mxl::SafeModFolderName("mxl2012-lt"), "plain names allowed");
	Check(mxl::ModTargetDir(d2r, "PriorMod").empty() && mxl::ModTargetDir(d2r, "OtherMod").empty(),
	      "never target another mod, even a safe folder name");
	const std::string mod = mxl::ModTargetDir(d2r, "mxl2012");
	Check(mxl::PathIsOrUnder(mod, mod) && mxl::PathIsOrUnder(mod + bs + "mxl2012.mpq" + bs + "x.txt", mod) &&
	          mxl::PathIsOrUnder(mod + "/a/b", mod),
	      "files inside the mod folder");
	Check(!mxl::PathIsOrUnder(mod + "-old", mod) && !mxl::PathIsOrUnder(d2r + bs + "D2R.exe", mod) &&
	          !mxl::PathIsOrUnder(d2r + bs + "mods" + bs + "MedianXL", mod) && !mxl::PathIsOrUnder(d2r, mod),
	      "the rest of the D2R folder is outside");
	Check(!mxl::PathIsOrUnder(mod + bs + ".." + bs + "MedianXL", mod) && !mxl::PathIsOrUnder(mod + "/../../D2R.exe", mod),
	      "a '..' segment never counts as inside");
	Check(mxl::PathIsOrUnder("c:/program files (x86)/diablo ii resurrected/MODS/MXL2012/x", mod), "case and separators");

	// the marker
	std::string m = mxl::MakeMarker("id1", "0.70.0");
	Check(mxl::CheckMarker(m, "id1") == mxl::MarkerVerdict::Ours, "our marker, our id");
	Check(mxl::CheckMarker(m, "") == mxl::MarkerVerdict::Ours, "our marker, no id in the state yet");
	Check(mxl::CheckMarker(m, "id2") == mxl::MarkerVerdict::OtherId, "our marker, another state");
	Check(mxl::CheckMarker("", "id1") == mxl::MarkerVerdict::None, "no marker: not ours");
	Check(mxl::CheckMarker("{nope", "id1") == mxl::MarkerVerdict::Unreadable, "damaged marker");
	Check(mxl::CheckMarker(R"({"made_by": "another installer", "id": "id1"})", "id1") == mxl::MarkerVerdict::Unreadable,
	      "another program's marker is not ours");
	Check(mxl::CheckMarker(R"({"made_by": "D2R-XL 2012 Downloader"})", "id1") == mxl::MarkerVerdict::Unreadable, "marker without id");
	Check(std::string(mxl::MarkerMadeBy) == "D2R-XL 2012 Downloader", "marker made_by unchanged by the rename (old installs stay ours)");
	Check(mxl::CheckMarker(R"({"made_by": "D2R-XL 2012 Downloader", "id": "id1", "version": "0.1.30"})", "id1") == mxl::MarkerVerdict::Ours,
	      "a marker an older downloader wrote is ours");
	mxl::Json j;
	std::string err;
	Check(mxl::Json::Parse(m, j, err) && j["made_by"].Str() == mxl::MarkerMadeBy && j["version"].Str() == "0.70.0", "marker content");

	// the plan never deletes the marker or the downloads in progress
	mxl::Manifest next;
	mxl::ParseManifest(ManifestText(F("a.txt", H1)), next, err);
	std::vector<std::string> local = {"a.txt", mxl::InstallMarkerName, std::string(mxl::DownloadFolderName) + "/" + H2 + ".part",
	                                  std::string(mxl::DownloadFolderName) + "/7z/a.txt", "old.txt"};
	mxl::InstallPlan plan = mxl::PlanInstall(next, local, [](const std::string& p) { return p == "a.txt" ? H1 : std::string(); });
	Check(plan.remove.size() == 1 && plan.remove[0] == "old.txt" && plan.fetch.empty(), "marker and mxl2012-download/ kept, old.txt removed");

	// D2RLoader's version
	Check(mxl::LoaderVersionMatches("1.3.1-beta", "1.3.1-beta") && mxl::LoaderVersionMatches("1.3.1", "1.3.1-beta") &&
	          mxl::LoaderVersionMatches("1.3.1.0", "1.3.1-beta"),
	      "D2RLoader 1.3.1 matches");
	Check(!mxl::LoaderVersionMatches("1.3.0", "1.3.1-beta") && !mxl::LoaderVersionMatches("1.4.0", "1.3.1-beta") &&
	          !mxl::LoaderVersionMatches("", "1.3.1-beta") && !mxl::LoaderVersionMatches("1.3.1.2", "1.3.1-beta") &&
	          !mxl::LoaderVersionMatches("unknown version", "1.3.1-beta"),
	      "other D2RLoader versions do not");
}

// A ByteSource over memory, for the damaged-archive cases.
class MemSource : public mxl::ByteSource {
public:
	explicit MemSource(std::string d) : d_(std::move(d)) {}
	bool Read(void* buf, size_t& size) override {
		size = std::min(size, d_.size() - size_t(pos_));
		std::memcpy(buf, d_.data() + pos_, size);
		pos_ += int64_t(size);
		return true;
	}
	bool Seek(int64_t& pos, int origin) override {
		int64_t base = origin == 0 ? 0 : origin == 1 ? pos_ : int64_t(d_.size());
		if (base + pos < 0 || base + pos > int64_t(d_.size()))
			return false;
		pos_ = pos = base + pos;
		return true;
	}

private:
	std::string d_;
	int64_t pos_ = 0;
};

std::string ReadAll(const std::string& path) {
	std::ifstream f(path, std::ios::binary);
	std::stringstream ss;
	ss << f.rdbuf();
	return ss.str();
}

// Extract everything; out: path -> sha256 (directories: "dir").
bool Unpack(mxl::ByteSource& src, std::map<std::string, std::string>& out, std::string& err, mxl::SevenZipStats* stats = nullptr,
            size_t skip = SIZE_MAX) {
	mxl::SevenZipArchive a;
	if (!a.Open(src, err))
		return false;
	mxl::Sha256 h;
	std::string cur;
	mxl::SevenZipArchive::Sink s;
	s.begin = [&](size_t i) {
		const auto& e = a.entries()[i];
		if (e.dir) {
			out[e.path] = "dir";
			return false;
		}
		if (i == skip)
			return false;
		h = mxl::Sha256();
		cur = e.path;
		return true;
	};
	s.data = [&](const uint8_t* p, size_t n) {
		h.Update(p, n);
		return true;
	};
	s.end = [&](size_t i) {
		if (i != skip && !a.entries()[i].dir)
			out[cur] = h.HexDigest();
		return true;
	};
	s.progress = [](uint64_t) { return true; };
	return a.Extract(s, err, stats);
}

// tests/data/sample.7z: made by tests/data/make_sample_7z.py with the release's 7-Zip switches (solid LZMA2, and a BCJ
// block for the .dll); sample.json lists its files with their sha256.
void TestSevenZip() {
	const std::string dir = MXL_TEST_DATA;
	std::string archive = ReadAll(dir + "/sample.7z"), listing = ReadAll(dir + "/sample.json"), err;
	mxl::Json want;
	Check(!archive.empty() && mxl::Json::Parse(listing, want, err) && want["files"].size() >= 7, "sample.7z and sample.json present");
	MemSource src(archive);
	std::map<std::string, std::string> got;
	mxl::SevenZipStats stats;
	Check(Unpack(src, got, err, &stats), ("sample.7z extracts: " + err).c_str());
	size_t same = 0;
	for (const auto& f : want["files"].items())
		same += got["mxl2012/" + f["path"].Str()] == f["sha256"].Str();
	Check(same == want["files"].size(), "every file's sha256 matches sample.json");
	Check(got["mxl2012/d2rloader/patches"] == "dir", "the empty folder is listed");
	Check(got.count("mxl2012/mxl2012.mpq/data/empty.txt") && got["mxl2012/mxl2012.mpq/data/empty.txt"] == mxl::Sha256Hex("", 0), "empty file");
	Check(got.count("mxl2012/modinfo.json"), "UTF-8 content, plain name");
	Check(stats.streamedBlocks >= 1 && stats.memoryBlocks >= 1, "a streamed LZMA2 block and an in-memory BCJ block");
	Check(stats.peakBuffer > 0 && stats.peakBuffer <= (64u << 20), "decode buffers stay small for a small dictionary");

	{  // a skipped file's bytes are decoded but not handed out; the rest still checks
		MemSource s2(archive);
		std::map<std::string, std::string> part;
		mxl::SevenZipArchive probe;
		MemSource s3(archive);
		probe.Open(s3, err);
		size_t big = 0;
		for (size_t i = 0; i < probe.entries().size(); ++i)
			if (probe.entries()[i].path.find("big.txt") != std::string::npos)
				big = i;
		Check(Unpack(s2, part, err, nullptr, big) && !part.count("mxl2012/mxl2012.mpq/data/global/excel/big.txt") &&
		          part["mxl2012/modinfo.json"] == got["mxl2012/modinfo.json"],
		      "skipping a file");
	}
	{  // one flipped byte in the packed data: refused (CRC or LZMA error)
		std::string bad = archive;
		bad[64] = char(bad[64] ^ 0x5a);
		MemSource s2(bad);
		std::map<std::string, std::string> x;
		Check(!Unpack(s2, x, err), "a damaged archive is refused");
	}
	{  // cut short: the header at the end is missing
		MemSource s2(archive.substr(0, archive.size() / 2));
		std::map<std::string, std::string> x;
		Check(!Unpack(s2, x, err), "a truncated archive is refused");
	}
	{
		MemSource s2("not a 7z archive at all");
		std::map<std::string, std::string> x;
		Check(!Unpack(s2, x, err), "junk is refused");
	}
}

// docs/launcher.md "Coexisting with the official Median XL": the default folders never land in the official one's.
void TestGameProcessName() {
	Check(mxl::IsGameProcessName("D2R.exe"), "D2R.exe is the game");
	Check(mxl::IsGameProcessName(R"(C:\Program Files (x86)\Diablo II Resurrected\d2r.EXE)"), "full path, any case");
	Check(mxl::IsGameProcessName("D2RLoader.exe"), "D2RLoader.exe is the game");
	Check(mxl::IsGameProcessName("D2RLoader-s2.exe"), "a slot's renamed loader is the game");
	Check(!mxl::IsGameProcessName("D2R-XL-2012-Launcher.exe"), "the launcher is not the game");
	Check(!mxl::IsGameProcessName("Diablo II Resurrected Launcher.exe"), "Battle.net's launcher is not the game");
	Check(!mxl::IsGameProcessName("BlizzardError.exe"), "the crash reporter is not the game");
	Check(!mxl::IsGameProcessName("D2R.exe.bak"), "not an exe name");
	Check(!mxl::IsGameProcessName(""), "empty");
}

void TestCoexist() {
	const std::string bs(1, char(92));
	const std::string local = "C:" + bs + "Users" + bs + "p" + bs + "AppData" + bs + "Local";
	const std::string roaming = "C:" + bs + "Users" + bs + "p" + bs + "AppData" + bs + "Roaming";
	std::string data = mxl::DefaultDataDir(local);
	Check(data == local + bs + "mxl2012", "data folder %LOCALAPPDATA%\\mxl2012");
	const std::string mod = mxl::ModTargetDir("C:" + bs + "Program Files (x86)" + bs + "Diablo II Resurrected", "mxl2012");
	for (const std::string& p : {data, mod, data + bs + "download"})
		Check(!mxl::OfficialMedianXLPath(p, local, roaming), "the launcher's folders are not the official Median XL's");
	Check(mxl::OfficialMedianXLPath(local + bs + "mxl-launcher", local, roaming) &&
	          mxl::OfficialMedianXLPath(local + bs + "MXL-Launcher" + bs + "game", local, roaming),
	      "the official launcher folder is refused");
	Check(mxl::OfficialMedianXLPath(roaming + "/MedianXL/save", local, roaming) && mxl::OfficialMedianXLPath(local + bs + "MedianXL", local, roaming),
	      "%APPDATA%\\MedianXL and %LOCALAPPDATA%\\MedianXL are refused");
	Check(mxl::OfficialMedianXLPath("C:" + bs + "Program Files (x86)" + bs + "Diablo II", local, roaming) &&
	          mxl::OfficialMedianXLPath("E:" + bs + "Games" + bs + "diablo ii" + bs + "mxl2012", local, roaming),
	      "a classic Diablo II folder is refused");
	Check(!mxl::OfficialMedianXLPath("C:" + bs + "Program Files (x86)" + bs + "Diablo II Resurrected", local, roaming) &&
	          !mxl::OfficialMedianXLPath(local + bs + "mxl-launcher-x", local, roaming) && !mxl::OfficialMedianXLPath(local + bs + "MedianXL2", local, roaming),
	      "similar names are not refused");
}

void TestToml() {
	std::string t = "# head\n[d2rloader]\n# Launch this mod automatically.\ndefault_mod = \"\"  # comment\ncheck_for_updates = true\n\n[d2rloader.backups]\nenabled = true\n";
	std::string u = mxl::SetTomlKey(t, "d2rloader", "default_mod", "\"mxl2012\"");
	Check(mxl::GetTomlKey(u, "d2rloader", "default_mod") == "\"mxl2012\"" && u.find("# comment") != std::string::npos, "replace keeps the comment");
	u = mxl::SetTomlKey(u, "d2rloader", "check_for_updates", "false");
	Check(mxl::GetTomlKey(u, "d2rloader", "check_for_updates") == "false", "replace a bool");
	Check(mxl::GetTomlKey(u, "d2rloader.backups", "enabled") == "true", "other section untouched");
	u = mxl::SetTomlKey(u, "d2rloader", "skip_title_screen", "true");
	Check(mxl::GetTomlKey(u, "d2rloader", "skip_title_screen") == "true" && mxl::GetTomlKey(u, "d2rloader.backups", "skip_title_screen").empty(),
	      "a missing key is added in its own section");
	u = mxl::SetTomlKey(u, "d2rcore.stash", "add_shared_tabs", "7");
	Check(mxl::GetTomlKey(u, "d2rcore.stash", "add_shared_tabs") == "7", "a missing section is appended");
	std::string c = "[a]\r\nx = 1\r\n";
	std::string cu = mxl::SetTomlKey(c, "a", "x", "2");
	Check(cu == "[a]\r\nx = 2\r\n", "CRLF kept");
	Check(mxl::SetTomlKey("[a]\nx = 1", "a", "x", "2") == "[a]\nx = 2", "no final newline stays without one");
	Check(mxl::SetTomlKey("[a]\n# x = 1\n", "a", "x", "2") == "[a]\nx = 2\n", "commented template replaced");
	Check(mxl::GetTomlKey("[a]\ns = \"a # b\" # c\n", "a", "s") == "\"a # b\"", "# inside quotes is no comment");
}

// docs/bugs.md #512: the kept mod d2rloader.toml gets [d2rcore.save_format] mode = "extended", nothing else changes.
void TestSaveFormat() {
	// The player's file of #512: another mod's settings, no save format table.
	std::string player = "# other mod settings\n[d2rloader]\ndefault_mod = \"OtherMod\"\n\n[d2rcore.stash]\nadd_shared_tabs = 100  # big stash\n";
	Check(mxl::SaveFormatMode(player).empty(), "missing table: no save format");
	std::string fixed = mxl::SetExtendedSaveFormat(player);
	Check(fixed == player + "\n[d2rcore.save_format]\nmode = \"extended\"\n", "missing table: appended, the rest as it was");
	Check(mxl::SaveFormatMode(fixed) == "extended", "missing table: extended after the fix");
	// The table without the key (a commented template stays as a comment).
	std::string noKey = "[a]\nb = 1\n[d2rcore.save_format]\n# mode = \"retail\"\n[c]\nd = 2\n";
	Check(mxl::SaveFormatMode(noKey).empty(), "table without key: no save format");
	Check(mxl::SetExtendedSaveFormat(noKey) == "[a]\nb = 1\n[d2rcore.save_format]\nmode = \"extended\"\n# mode = \"retail\"\n[c]\nd = 2\n",
	      "table without key: the key goes under the header");
	Check(mxl::SetExtendedSaveFormat("[d2rcore.save_format]") == "[d2rcore.save_format]\nmode = \"extended\"\n", "header on the last line, no newline");
	Check(mxl::SetExtendedSaveFormat("[d2rcore.save_format]\r\n[x]\r\ny = 1") == "[d2rcore.save_format]\r\nmode = \"extended\"\r\n[x]\r\ny = 1",
	      "table without key, CRLF, no final newline");
	// mode = "retail": only the value changes, its comment and indent stay.
	std::string retail = "[d2rcore.save_format]\n  mode = \"retail\"  # set by another mod\n[d2rcore.player]\nmode = \"retail\"\n";
	Check(mxl::SaveFormatMode(retail) == "retail", "retail read");
	Check(mxl::SetExtendedSaveFormat(retail) == "[d2rcore.save_format]\n  mode = \"extended\" # set by another mod\n[d2rcore.player]\nmode = \"retail\"\n",
	      "retail replaced in place, another table's mode untouched");
	Check(mxl::SetExtendedSaveFormat("d2rcore.save_format.mode = 'retail'\n[b]\n") == "d2rcore.save_format.mode = \"extended\"\n[b]\n", "dotted key replaced");
	Check(mxl::SaveFormatMode("[b]\nd2rcore.save_format.mode = \"extended\"\n").empty(), "a dotted key inside another table does not count");
	// Already extended: the same bytes back (quotes, comments, BOM, CRLF as written).
	for (const char* ok : {"[d2rcore.save_format]\nmode = \"extended\"\n", "\xEF\xBB\xBF[d2rcore.save_format]\r\nmode='extended' # Median\r\n",
	                       "d2rcore.save_format.mode = \"extended\"\n[x]\n"}) {
		Check(mxl::SaveFormatMode(ok) == "extended", "already extended: read");
		Check(mxl::SetExtendedSaveFormat(ok) == ok, "already extended: unchanged");
	}
	// Comments, CRLF and a BOM are kept.
	std::string crlf = "\xEF\xBB\xBF# my settings\r\n[d2rloader]\r\ndefault_mod = \"mxl2012\" # mine\r\n\r\n[d2rcore.save_format]\r\nmode = \"retail\"\r\n";
	Check(mxl::SetExtendedSaveFormat(crlf) ==
	          "\xEF\xBB\xBF# my settings\r\n[d2rloader]\r\ndefault_mod = \"mxl2012\" # mine\r\n\r\n[d2rcore.save_format]\r\nmode = \"extended\"\r\n",
	      "BOM, CRLF and comments kept (retail replaced)");
	std::string crlfMissing = "# my settings\r\n[d2rloader]\r\ndefault_mod = \"mxl2012\" # mine\r\n";
	Check(mxl::SetExtendedSaveFormat(crlfMissing) == crlfMissing + "\r\n[d2rcore.save_format]\r\nmode = \"extended\"\r\n", "CRLF file gets a CRLF table");
	Check(mxl::SaveFormatMode(mxl::SetExtendedSaveFormat("")) == "extended", "an empty file gets the table");
	Check(mxl::SaveFormatMode("[d2rcore.save_format]\n# mode = \"extended\"\n").empty(), "a commented key does not count");
}

// #528: one migration, followed by player choice. Same marker as the Python installer.
void TestStatRangesMigration() {
	const std::string marker = "# mxl2012 migration: ctrl-stat-ranges-on-v1\n";
	for (const std::string& text : {std::string(""), std::string("[d2rcore.items]\n# item_stat_ranges = false\n"),
	     std::string("d2rcore.items.item_stat_ranges = false # mine\n[x]\nitem_stat_ranges = false\n"),
	     std::string("[d2rcore.items]\n  item_stat_ranges = false # mine")}) {
		auto out = mxl::MigrateItemStatRanges(text);
		Check(mxl::ItemStatRanges(out) == "true", "old config migrated to true");
		Check(mxl::MigrateItemStatRanges(out) == out, "migration is idempotent");
		auto edited = mxl::ForceTomlKey(out, "d2rcore.items", "item_stat_ranges", "false");
		Check(mxl::MigrateItemStatRanges(edited) == edited, "later false stays byte for byte");
	}
	std::string dotted = "d2rcore.items.item_stat_ranges = false # mine\n[x]\nitem_stat_ranges = false\n";
	Check(mxl::MigrateItemStatRanges(dotted) == marker + "d2rcore.items.item_stat_ranges = true # mine\n[x]\nitem_stat_ranges = false\n", "dotted key, comment and unrelated table kept");
	std::string crlf = "\xEF\xBB\xBF[d2rcore.items]\r\n  item_stat_ranges = false # mine";
	Check(mxl::MigrateItemStatRanges(crlf) == "\xEF\xBB\xBF# mxl2012 migration: ctrl-stat-ranges-on-v1\r\n[d2rcore.items]\r\n  item_stat_ranges = true # mine", "BOM, CRLF, indent, comment and no final newline kept");
	Check(mxl::MigrateItemStatRanges(marker) == marker, "removed key stays removed");
}

// docs/bugs.md #498: the mod's d2rloader.toml keys (ModConfigKeys) with tools/install_mod.py ensure_toml_key's rules.
void TestModConfigKeys() {
	const std::string R = "always_enable_rotw_legacy_graphics_keybind";
	const mxl::ModConfigKey* rotw = nullptr;
	for (const auto& k : mxl::ModConfigKeys)
		if (k.key == R)
			rotw = &k;
	Check(rotw && !rotw->keepHandSet && std::string(rotw->section) == "d2rcore.player" && std::string(rotw->value) == "true",
	      "the RotW legacy toggle is a forced mod config key (owner decision 2026-11-04)");
	for (const auto& k : mxl::ModConfigKeys)
		Check(k.keepHandSet == (std::string(k.key) == "item_stat_ranges"), "only ranges respect edits after migration");
	if (!rotw)
		return;
	auto apply = [](std::string text) {  // what EnsureExtendedSaves + EnsureModConfigKeys leave in the mod's file
		for (const auto& k : mxl::ModConfigKeys)
			text = mxl::ApplyModConfigKey(text, k);
		return text;
	};
	// The owner's kept mod file (2026-10-30, template layout): only the commented line. D2RLoader's game-wide file says false;
	// the mod's own file wins, so the mod's file must say true. The game-wide text is never handed to these functions.
	const std::string global = "[d2rcore.player]\nenable_respec = false\nalways_enable_rotw_legacy_graphics_keybind = false\n";
	std::string kept = "# mxl2012 migration: ctrl-stat-ranges-on-v1\n[d2rcore.save_format]\nmode = \"extended\"\n\n[d2rcore.player]\n# Keep the Toggle Renderer keybind available while "
	                   "playing a RotW character.\n# " + R + " = true\n\n[d2rcore.items]\nitem_stat_ranges = true\n\n[d2rcore.stash]\nadd_shared_tabs = 2\n";
	std::string was = "x", fixed = mxl::ApplyModConfigKey(kept, *rotw, &was);
	Check(was.empty() && fixed == Without(kept, "# " + R + " = true\n").insert(kept.find("# " + R), R + " = true\n"),
	      "commented template line in the kept mod file becomes the key, nothing else changes");
	Check(mxl::TableKeyValue(fixed, "d2rcore.player", R) == "true" && mxl::TableKeyValue(global, "d2rcore.player", R) == "false",
	      "mod file true, game-wide false stays the player's");
	Check(apply(kept) == fixed, "all keys: only the RotW key changed");
	for (const std::string& line : {"#" + R + "=true", "  ##   " + R + " = false   # D2RLoader default", "#\t" + R + " = true"}) {
		std::string t = "[d2rcore.player]\nenable_respec = false\n" + line + "\n[d2rcore.stash]\n";
		Check(mxl::ApplyModConfigKey(t, *rotw) == "[d2rcore.player]\nenable_respec = false\n" + R + " = true\n[d2rcore.stash]\n",
		      ("commented line with other spacing replaced: " + line).c_str());
	}
	// A fresh install: the release's file (0.1.10 layout) has it; a file without it gets it under the header or a new table.
	std::string shipped = "# mxl2012 migration: ctrl-stat-ranges-on-v1\n[d2rcore.save_format]\nmode = \"extended\"\n\n[d2rcore.player]\n" + R + " = true\n\n[d2rcore.items]\nitem_stat_ranges = true\n"
	                      "\n[d2rcore.stash]\nadd_shared_tabs = 2\n";
	Check(apply(shipped) == shipped, "the shipped file is left as it is");
	Check(mxl::ApplyModConfigKey("[d2rcore.player]\nenable_respec = false\n", *rotw) == "[d2rcore.player]\n" + R + " = true\nenable_respec = false\n",
	      "under the header");
	Check(mxl::ApplyModConfigKey("[d2rloader]\ndefault_mod = \"x\"\n", *rotw) == "[d2rloader]\ndefault_mod = \"x\"\n\n[d2rcore.player]\n" + R + " = true\n",
	      "the table appended after one blank line");
	Check(mxl::ApplyModConfigKey("", *rotw) == "[d2rcore.player]\n" + R + " = true\n", "an empty file");
	Check(mxl::TableKeyValue(apply(""), "d2rcore.player", R) == "true" && mxl::SaveFormatMode(apply("")) == "extended" &&
	          mxl::ItemStatRanges(apply("")) == "true",
	      "every key in an empty file");
	// Set by hand or left by D2RLoader 1.3.1's template (uncommented false): forced to true in place, also the dotted key and a
	// header with a comment (owner decision 2026-11-04); the comment and indent stay. The game-wide text stays false.
	const std::pair<std::string, std::string> handSet[] = {
		{"[d2rcore.player]\n" + R + " = false # mine\n", "[d2rcore.player]\n" + R + " = true # mine\n"},
		{"d2rcore.player." + R + " = false\n[a]\nb = 1\n", "d2rcore.player." + R + " = true\n[a]\nb = 1\n"},
		{"[d2rcore.player] # player\n  " + R + "= false\n", "[d2rcore.player] # player\n  " + R + " = true\n"},
		{"[d2rcore.player]\n" + R + " = false", "[d2rcore.player]\n" + R + " = true"},
		{"[d2rcore.player]\n" + R + " = \"true\"\n", "[d2rcore.player]\n" + R + " = \"true\"\n"},
	};
	for (const auto& [t, want] : handSet)
		Check(mxl::ApplyModConfigKey(t, *rotw, &was) == want && was == mxl::TableKeyValue(t, "d2rcore.player", R),
		      ("hand-set value forced to true: " + t).c_str());
	std::string tmpl = "[d2rcore.player]\n# Keep the Toggle Renderer keybind ...\n" + R + " = false\nenable_respec = false\n";
	std::string fromTmpl = apply(tmpl);
	Check(fromTmpl.rfind("# mxl2012 migration: ctrl-stat-ranges-on-v1\n[d2rcore.player]\n# Keep the Toggle Renderer keybind ...\n" + R + " = true\nenable_respec = false\n", 0) == 0 &&
	          fromTmpl.find(R + " = false") == std::string::npos,
	      "D2RLoader's template false becomes true in place");
	Check(mxl::ApplyModConfigKey(fixed, *rotw) == fixed, "a forced file comes back unchanged");
	// Saves stay forced; ranges now migrate once (#528).
	Check(mxl::ItemStatRanges(apply("[d2rcore.items]\nitem_stat_ranges = true\n")) == "true", "stat ranges migrated on");
	Check(mxl::SaveFormatMode(apply("[d2rcore.save_format]\nmode = \"retail\"\n")) == "extended", "save format forced extended");
	std::string crlf = "\xEF\xBB\xBF[d2rcore.player]\r\n# " + R + " = true\r\nenable_respec = false\r\n";
	Check(mxl::ApplyModConfigKey(crlf, *rotw) == "\xEF\xBB\xBF[d2rcore.player]\r\n" + R + " = true\r\nenable_respec = false\r\n", "BOM and CRLF kept");
	Check(mxl::ApplyModConfigKey("\xEF\xBB\xBF[d2rloader]\r\n", *rotw) == "\xEF\xBB\xBF[d2rloader]\r\n\r\n[d2rcore.player]\r\n" + R + " = true\r\n",
	      "BOM and CRLF in a new table");
}

// docs/bugs.md #535: [d2rcore.stash] add_shared_tabs at least 2 (5 shared pages, as a RotW game has), the rules of
// tools/install_mod.py ensure_toml_min: a larger value stays (items on the pages past it), a smaller one is raised.
void TestSharedTabsMin() {
	const std::string K = "add_shared_tabs";
	const mxl::ModConfigKey* tabs = nullptr;
	for (const auto& k : mxl::ModConfigKeys)
		if (k.key == K)
			tabs = &k;
	Check(tabs && tabs->atLeast && !tabs->keepHandSet && std::string(tabs->section) == "d2rcore.stash" && std::string(tabs->value) == "2",
	      "add_shared_tabs is a minimum of 2");
	if (!tabs)
		return;
	std::string was = "x";
	const std::string tmpl = "[d2rcore.stash]\n# Add more shared stash tabs after the vanilla tabs.\n# add_shared_tabs = 0\n\n# x\nset_materials_limit = 99\n";
	const std::string fromTmpl = "[d2rcore.stash]\n# Add more shared stash tabs after the vanilla tabs.\nadd_shared_tabs = 2\n\n# x\nset_materials_limit = 99\n";
	Check(mxl::ApplyModConfigKey(tmpl, *tabs, &was) == fromTmpl && was.empty(), "D2RLoader's commented template line becomes 2");
	const std::pair<std::string, std::string> raised[] = {
		{"[d2rcore.stash]\nadd_shared_tabs = 0\n", "[d2rcore.stash]\nadd_shared_tabs = 2\n"},
		{"[d2rcore.stash]\nadd_shared_tabs = 1 # mine\n", "[d2rcore.stash]\nadd_shared_tabs = 2 # mine\n"},
		{"[d2rcore.stash]\nadd_shared_tabs = \"x\"\n", "[d2rcore.stash]\nadd_shared_tabs = 2\n"},
		{"d2rcore.stash.add_shared_tabs = 1\n", "d2rcore.stash.add_shared_tabs = 2\n"},
		{"[d2rcore.other]\nadd_shared_tabs = 9\n", "[d2rcore.other]\nadd_shared_tabs = 9\n\n[d2rcore.stash]\nadd_shared_tabs = 2\n"},
		{"", "[d2rcore.stash]\nadd_shared_tabs = 2\n"},
	};
	for (const auto& [t, want] : raised)
		Check(mxl::ApplyModConfigKey(t, *tabs) == want, ("raised to 2: " + t).c_str());
	const std::string kept[] = {"[d2rcore.stash]\nadd_shared_tabs = 2\n", "[d2rcore.stash]\nadd_shared_tabs = 100  # big stash\n",
	                            "d2rcore.stash.add_shared_tabs = 7\n[a]\nb = 1\n", "\xEF\xBB\xBF[d2rcore.stash]\r\nadd_shared_tabs = 3\r\n"};
	for (const std::string& keep : kept)
		Check(mxl::ApplyModConfigKey(keep, *tabs) == keep, ("a value of 2 or more stays: " + keep).c_str());
}

// docs/bugs.md #53: D2RLoader's default mod and stray copies of the plugin.
void TestEnvironment() {
	const std::string bs(1, char(92));
	std::string toml = "[d2rloader]\n# Launch this mod automatically.\ndefault_mod = \"MedianXL\"  # set by the gear\nlaunch_arguments = \"-w\"\n\n[d2rcore.stash]\nadd_shared_tabs = 3\n";
	mxl::DefaultModCheck c = mxl::CheckDefaultMod(toml, true, "mxl2012");
	Check(!c.ok && c.mod == "MedianXL" && !c.configMissing, "default_mod MedianXL is not ours");
	Check(mxl::DefaultModWarning(c, "mxl2012") == "Started by hand, D2RLoader starts the mod MedianXL, not mxl2012 (Play starts mxl2012)", "warning names the mod D2RLoader starts");
	std::string fixed = mxl::SetDefaultMod(toml, "mxl2012");
	Check(mxl::CheckDefaultMod(fixed, true, "mxl2012").ok, "fixed config names D2R-XL 2012");
	Check(fixed == "[d2rloader]\n# Launch this mod automatically.\ndefault_mod = \"mxl2012\" # set by the gear\nlaunch_arguments = \"-w\"\n\n[d2rcore.stash]\nadd_shared_tabs = 3\n",
	      "only default_mod changes");
	Check(mxl::CheckDefaultMod("[d2rloader]\ndefault_mod = 'MXL2012'\n", true, "mxl2012").ok, "single quotes, any case");
	Check(mxl::DefaultModWarning(mxl::CheckDefaultMod("[d2rloader]\ndefault_mod = \"mxl2012\"\n", true, "mxl2012"), "mxl2012").empty(), "no warning when ours");
	mxl::DefaultModCheck none = mxl::CheckDefaultMod("[d2rloader]\ndefault_mod = \"\"\n", true, "mxl2012");
	Check(!none.ok && none.mod.empty() && mxl::DefaultModWarning(none, "mxl2012").find("no default mod") != std::string::npos, "empty default_mod");
	Check(!mxl::CheckDefaultMod("[d2rloader]\n# default_mod = \"mxl2012\"\n", true, "mxl2012").ok, "a commented template is no default mod");
	Check(!mxl::CheckDefaultMod("[other]\ndefault_mod = \"mxl2012\"\n", true, "mxl2012").ok, "default_mod of another section does not count");
	mxl::DefaultModCheck missing = mxl::CheckDefaultMod("", false, "mxl2012");
	Check(!missing.ok && missing.configMissing && mxl::DefaultModWarning(missing, "mxl2012").find("no settings file") != std::string::npos, "no config file");
	Check(mxl::CheckDefaultMod(mxl::SetDefaultMod("", "mxl2012"), true, "mxl2012").ok, "a missing config gets the section and key");
	std::string bom = "\xEF\xBB\xBF[d2rloader]\r\ndefault_mod = \"Old\"\r\n";
	Check(!mxl::CheckDefaultMod(bom, true, "mxl2012").ok && mxl::CheckDefaultMod(bom, true, "mxl2012").mod == "Old", "a BOM before the section");
	Check(mxl::SetDefaultMod(bom, "mxl2012") == "\xEF\xBB\xBF[d2rloader]\r\ndefault_mod = \"mxl2012\"\r\n", "BOM and CRLF kept");
	Check(mxl::TomlUnquote(" \"a b\" ") == "a b" && mxl::TomlUnquote("x") == "x" && mxl::TomlUnquote("\"") == "\"", "TomlUnquote");

	Check(mxl::IsOurPluginFile("mxl2012-core.dll", "", "") && mxl::IsOurPluginFile("MXL2012-Core-0.68.dll", "", "") && mxl::IsOurPluginFile("mxl2012-core (1).dll", "", ""),
	      "plugin by file name");
	Check(mxl::IsOurPluginFile("renamed.dll", "D2R-XL 2012", "") && mxl::IsOurPluginFile("x.dll", "", "D2R-XL 2012 core plugin (mxl2012-core)"), "plugin by version resource");
	Check(!mxl::IsOurPluginFile("loot.dll", "Loot Filter", "Loot filter plugin") && !mxl::IsOurPluginFile("mxl2012-core.txt", "", "") &&
	          !mxl::IsOurPluginFile("mxl2012-core-off.txt", "", "") && !mxl::IsOurPluginFile("D2R-XL-2012-Launcher.exe", "mxl2012", ""),
	      "other plugins, text files and exes are not ours");

	mxl::DefaultModCheck prior = mxl::CheckDefaultMod("[d2rloader]\ndefault_mod = \"PriorMod\"\n", true, "mxl2012");
	Check(!prior.ok && mxl::DefaultModWarning(prior, "mxl2012") == "Started by hand, D2RLoader starts the mod PriorMod, not mxl2012 (Play starts mxl2012)",
	      "another mod warns by name");
	Check(mxl::IsOurPluginFile("renamed.dll", "mxl2012", ""), "current plugin ProductName");
	Check(!mxl::IsOurPluginFile("other-core.dll", "PriorMod", "PriorMod core plugin (other-core)"), "another mod's plugin is not ours");
	const uint32_t protectedMods[] = {mxl::NameHash("priormod")};
	Check(mxl::IsProtectedModFolder("PriorMod", protectedMods, 1) && !mxl::IsProtectedModFolder("Other", protectedMods, 1) &&
	          !mxl::IsProtectedModFolder("mxl2012") && !mxl::IsProtectedModFolder("Other"),
	      "protected mod folders by name hash, any case; ours and plain others are not");
	Check(mxl::NameHash("Other-Core.DLL") == 0x5089ea3du, "FNV-1a of the lowercased name");
	Check(mxl::CanMoveStrayPlugin(mxl::PluginPlace::OtherMod, "Other") && mxl::CanMoveStrayPlugin(mxl::PluginPlace::GameWide, ""),
	      "other stray copies can be moved");
	Check(mxl::PluginPlaceOf("mods/PriorMod/d2rloader/plugins/mxl2012-core.dll", "mxl2012") == mxl::PluginPlace::OtherMod,
	      "a copy in another mod still produces the other-mod warning");

	std::string mod;
	Check(mxl::PluginPlaceOf("d2rloader" + bs + "plugins" + bs + "mxl2012-core.dll", "mxl2012") == mxl::PluginPlace::GameWide, "game-wide plugins folder");
	Check(mxl::PluginPlaceOf("mods/MedianXL/d2rloader/plugins/mxl2012-core.dll", "mxl2012", &mod) == mxl::PluginPlace::OtherMod && mod == "MedianXL",
	      "another mod's plugins folder, its name as written");
	Check(mxl::PluginPlaceOf("MODS" + bs + "MXL2012" + bs + "D2RLoader" + bs + "Plugins" + bs + "mxl2012-core.dll", "mxl2012") == mxl::PluginPlace::OurMod,
	      "our own mod folder, any case");
	Check(mxl::PluginPlaceOf("mods/mxl2012/mxl2012-core.dll", "mxl2012") == mxl::PluginPlace::None && mxl::PluginPlaceOf("mxl2012-core.dll", "mxl2012") == mxl::PluginPlace::None &&
	          mxl::PluginPlaceOf("mods/../d2rloader/plugins/x.dll", "mxl2012") == mxl::PluginPlace::None,
	      "not a plugins folder");
	std::string g = mxl::StrayPluginWarning("C:" + bs + "D2R" + bs + "d2rloader" + bs + "plugins" + bs + "mxl2012-core.dll", mxl::PluginPlace::GameWide, "");
	Check(g == "An old copy of the D2R-XL 2012 plugin is in C:" + bs + "D2R" + bs + "d2rloader" + bs + "plugins" + bs + "mxl2012-core.dll: it loads with every mod. Move it away.",
	      "game-wide warning text");
	Check(mxl::StrayPluginWarning("p", mxl::PluginPlace::OtherMod, "MedianXL").find("starts the mod MedianXL") != std::string::npos &&
	          mxl::StrayPluginWarning("p", mxl::PluginPlace::OtherMod, "MedianXL", true) == "Old D2R-XL 2012 plugin in mods" + bs + "MedianXL: it loads with that mod",
	      "other-mod warning, long and brief");
	Check(mxl::StrayPluginWarning("p", mxl::PluginPlace::OurMod, "mxl2012").empty() && mxl::StrayPluginWarning("p", mxl::PluginPlace::None, "").empty(),
	      "no warning for the installed plugin");
	Check(mxl::RemovedPluginPath("C:" + bs + "L" + bs + "mxl2012", "2026-10-27", "d2rloader/plugins/mxl2012-core.dll") ==
	          "C:" + bs + "L" + bs + "mxl2012" + bs + "removed" + bs + "2026-10-27" + bs + "d2rloader" + bs + "plugins" + bs + "mxl2012-core.dll",
	      "moved under removed, date, relative path");
}

void TestPlay() {
	mxl::PlayInputs ready;
	ready.d2rFound = ready.loaderOk = ready.loaderFound = ready.installed = true;
	Check(mxl::PlayBlocked(ready).empty(), "play: D2R, D2RLoader 1.3.1 and an up-to-date install");
	auto blocked = [&](void (*change)(mxl::PlayInputs&), const char* part) {
		mxl::PlayInputs in = ready;
		change(in);
		return mxl::PlayBlocked(in).find(part) != std::string::npos;
	};
	Check(blocked([](mxl::PlayInputs& in) { in.d2rFound = false; }, "D2R folder"), "play: no D2R folder");
	for (const char* version : {"3.3", "3.4", "3.10", "3.2", "9.9", ""}) {  // a newer, older or unreadable D2R version plays
		mxl::PlayInputs in = ready;
		in.gameVersion = version;
		Check(mxl::PlayBlocked(in).empty(), "play: no D2R version blocks");
	}
	Check(blocked([](mxl::PlayInputs& in) { in.loaderFound = in.loaderOk = false; }, "install D2RLoader"), "play: no D2RLoader");
	Check(blocked([](mxl::PlayInputs& in) { in.loaderOk = false; }, "D2RLoader is not the version"), "play: another D2RLoader version");
	Check(blocked([](mxl::PlayInputs& in) { in.installed = false; }, "Install"), "play: not installed");
	Check(blocked([](mxl::PlayInputs& in) { in.installed = false, in.foreignMod = true; }, "not installed by this launcher"),
	      "play: a mod folder the launcher did not make");
	Check(blocked([](mxl::PlayInputs& in) { in.updateAvailable = true; }, "Update"), "play: an update is waiting");
	Check(blocked([](mxl::PlayInputs& in) { in.pending = true; }, "Repair"), "play: a stopped install or repair");
	Check(blocked([](mxl::PlayInputs& in) { in.gameRunning = true; }, "running"), "play: the game runs already");
	mxl::PlayInputs none;
	Check(mxl::PlayBlocked(none).find("D2R folder") != std::string::npos, "play: nothing known, the D2R folder comes first");

	// the mod is chosen on the command line (it wins over D2RLoader's default_mod), so Play neither reads nor writes default_mod
	Check(mxl::PlayArguments("mxl2012") == "-mod mxl2012", "play arguments name our mod");
	const std::string bs(1, char(92));
	std::string exe = "C:" + bs + "Program Files (x86)" + bs + "Diablo II Resurrected" + bs + "D2RLoader.exe";
	Check(mxl::PlayCommandLine(exe, "mxl2012") == "\"" + exe + "\" -mod mxl2012", "play command line: quoted exe, then -mod mxl2012");
	Check(mxl::PlayCommandLine("", "mxl2012").empty() && mxl::PlayCommandLine("C:" + bs + "a\"b" + bs + "D2RLoader.exe", "mxl2012").empty(),
	      "play command line: no exe, or one that cannot be quoted");
	Check(mxl::PlayCommandLine(exe, mxl::ProductFolder).find(" -mod mxl2012") != std::string::npos, "play starts the product's mod folder");
}

// Bug #539: every way the window closes logs its own line; Play closes it only after a good start with the setting on.
void TestWindowClose() {
	using mxl::WindowClose;
	const WindowClose all[] = {WindowClose::Closed, WindowClose::AfterPlay, WindowClose::SelfUpdate, WindowClose::Snapshot,
	                           WindowClose::SessionEnd};
	std::vector<std::string> lines;
	for (WindowClose w : all)
		lines.push_back(mxl::WindowCloseLine(w));
	bool distinct = true, prefixed = true;
	for (size_t i = 0; i < lines.size(); ++i) {
		prefixed = prefixed && lines[i].rfind("window: closed", 0) == 0;
		for (size_t j = i + 1; j < lines.size(); ++j)
			distinct = distinct && lines[i] != lines[j];
	}
	Check(prefixed, "window close: every line starts with \"window: closed\" (one search finds them all)");
	Check(distinct, "window close: each way has its own line");
	Check(mxl::WindowCloseLine(WindowClose::AfterPlay).find("after Play") != std::string::npos, "window close: after Play says so");

	Check(mxl::CloseAfterAction(true, true, true), "close after Play: started, setting on");
	Check(!mxl::CloseAfterAction(true, true, false), "close after Play: setting off keeps the window");
	Check(!mxl::CloseAfterAction(true, false, true), "close after Play: a failed start keeps the window (the error stays shown)");
	Check(!mxl::CloseAfterAction(false, true, true), "close after Play: other actions never close it");

	Check(mxl::GameStateChanged(false, true, false, true), "game timer: the game ended -> refresh (Play on again)");
	Check(mxl::GameStateChanged(false, true, true, false), "game timer: the game started outside -> refresh (Play off)");
	Check(!mxl::GameStateChanged(false, true, true, true) && !mxl::GameStateChanged(false, true, false, false),
	      "game timer: no change, no refresh");
	Check(!mxl::GameStateChanged(true, true, false, true), "game timer: not while an action runs");
	Check(!mxl::GameStateChanged(false, false, false, true), "game timer: no D2R folder, nothing to watch");

	Check(mxl::CrashLine(0xC0000005u, 0x7FF612345678ull) == "crash: exception 0xC0000005 at 0x7FF612345678; the launcher ends",
	      "crash line: code and address in hex");
	Check(mxl::CrashLine(0xE06D7363u, 0).find("0xE06D7363") != std::string::npos, "crash line: a C++ exception's code");
}

bool Near(float a, float b) { return a - b < 0.001f && b - a < 0.001f; }

void TestSvg() {
	std::vector<mxl::PathCmd> p;
	std::string e;
	Check(mxl::ParseSvgPath("M10 20l5-5h3v-2zm1,1", p, e) && p.size() == 6, "path: commands");
	Check(p[1].op == 'L' && Near(p[1].p[0], 15) && Near(p[1].p[1], 15), "relative line");
	Check(Near(p[2].p[0], 18) && Near(p[2].p[1], 15) && Near(p[3].p[1], 13), "h and v");
	Check(p[4].op == 'Z' && p[5].op == 'M' && Near(p[5].p[0], 11) && Near(p[5].p[1], 21), "move after close starts at the subpath start");
	p.clear();
	Check(mxl::ParseSvgPath("M0 0 1.5.5-2-3", p, e) && p.size() == 3 && Near(p[1].p[0], 1.5f) && Near(p[1].p[1], 0.5f) &&
	          Near(p[2].p[0], -2) && Near(p[2].p[1], -3), "numbers run together; pairs after M are lines");
	p.clear();
	Check(mxl::ParseSvgPath("M0 0c1 2 3 4 5 6s7 8 9 10", p, e) && p.size() == 3 && p[2].op == 'C' && Near(p[2].p[0], 7) && Near(p[2].p[1], 8) &&
	          Near(p[2].p[4], 14) && Near(p[2].p[5], 16), "s reflects the last control point");
	p.clear();
	Check(mxl::ParseSvgPath("M0 0Q3 3 6 0", p, e) && p[1].op == 'C' && Near(p[1].p[0], 2) && Near(p[1].p[1], 2) && Near(p[1].p[4], 6),
	      "q becomes a cubic");
	p.clear();
	Check(mxl::ParseSvgPath("M1e1 2E-1L.5 .5", p, e) && Near(p[0].p[0], 10) && Near(p[0].p[1], 0.2f), "exponents");
	Check(!mxl::ParseSvgPath("M0 0A1 1 0 0 1 2 2", p, e), "arcs refused");
	Check(!mxl::ParseSvgPath("M0 0L1", p, e), "missing number refused");
	Check(!mxl::ParseSvgPath("5 5", p, e), "number without a command refused");
	mxl::SvgIcon icon;
	Check(mxl::ParseSvgIcon("<svg xmlns=\"x\" viewBox=\"0 0 448 512\"><!-- c --><path d=\"M0 0h1v1z\"/><path d='M2 2h1z'/></svg>", icon, e) &&
	          Near(icon.viewBox[2], 448) && icon.path.size() == 7, "icon: viewBox and every path");
	Check(!mxl::ParseSvgIcon("<svg><path d=\"M0 0\"/></svg>", icon, e), "icon without viewBox refused");
	for (const char* name : {"comment.svg"}) {  // the icons the window embeds (launcher/res)
		std::ifstream f(std::string(MXL_RES_DIR) + "/" + name, std::ios::binary);
		std::stringstream ss;
		ss << f.rdbuf();
		Check(mxl::ParseSvgIcon(ss.str(), icon, e) && icon.path.size() > 3, name);
	}
}

// docs/launcher.md "Install D2RLoader": the ZIP reader on a ZIP laid out like D2RLoader's (data/make_sample_zip.py).
void TestZip() {
	Check(mxl::Crc32("123456789", 9) == 0xCBF43926u, "crc32 check value");
	Check(mxl::Crc32("", 0) == 0, "crc32 of nothing");
	const std::string dir = MXL_TEST_DATA;
	std::string zip = ReadAll(dir + "/sample-loader.zip"), listing = ReadAll(dir + "/sample-loader.json"), err;
	mxl::Json want;
	Check(!zip.empty() && mxl::Json::Parse(listing, want, err) && want["files"].size() == 5, "sample-loader.zip and .json present");
	std::vector<mxl::ZipEntry> entries;
	Check(mxl::ReadZipDirectory(zip, entries, err), ("sample-loader.zip directory: " + err).c_str());
	Check(entries.size() == 8, "eight entries");
	size_t same = 0, dirs = 0;
	for (const auto& e : entries) {
		if (e.IsDir()) {
			++dirs;
			continue;
		}
		std::string data;
		bool ok = mxl::ExtractZipEntry(zip, e, data, err);
		for (const auto& f : want["files"].items())
			same += ok && f["path"].Str() == e.name && f["sha256"].Str() == mxl::Sha256Hex(data.data(), data.size());
	}
	Check(same == 5 && dirs == 3, "every file unpacks to its sha256 (stored, fixed and dynamic blocks)");

	auto find = [&](const std::string& name) {
		for (const auto& e : entries)
			if (e.name == name)
				return e;
		return mxl::ZipEntry{};
	};
	{  // a damaged byte inside D2RCore.dll's deflate data: CRC or deflate error, never wrong bytes
		mxl::ZipEntry core = find("D2RCore.dll");
		std::string bad = zip, data;
		bad[size_t(core.localOffset) + 30 + core.name.size() + 2000] ^= 0x10;
		Check(!mxl::ExtractZipEntry(bad, core, data, err), "a damaged entry is refused");
	}
	{
		mxl::ZipEntry core = find("D2RCore.dll"), wrong = core;
		std::string data;
		wrong.crc ^= 1;
		Check(!mxl::ExtractZipEntry(zip, wrong, data, err) && err.find("CRC") != std::string::npos, "a CRC mismatch is refused");
		wrong = core;
		wrong.size -= 1;
		Check(!mxl::ExtractZipEntry(zip, wrong, data, err), "more data than the entry's size is refused");
		wrong = core;
		wrong.method = 14;
		Check(!mxl::ExtractZipEntry(zip, wrong, data, err) && err.find("method") != std::string::npos, "another method is refused");
		wrong = core;
		wrong.flags = 1;
		Check(!mxl::ExtractZipEntry(zip, wrong, data, err) && err.find("encrypted") != std::string::npos, "encryption is refused");
	}
	std::vector<mxl::ZipEntry> none;
	Check(!mxl::ReadZipDirectory("not a zip file, just some text that is long enough", none, err), "junk is refused");
	Check(!mxl::ReadZipDirectory(zip.substr(0, zip.size() / 2), none, err), "a truncated ZIP is refused");
	std::string out;
	const uint8_t stored[] = {0x01, 0x03, 0x00, 0xfc, 0xff, 'a', 'b', 'c'};
	Check(mxl::Inflate(stored, sizeof(stored), out, 3, err) && out == "abc", "a stored deflate block");
	Check(!mxl::Inflate(stored, sizeof(stored), out, 2, err), "output over the limit is refused");
	const uint8_t badlen[] = {0x01, 0x03, 0x00, 0xfc, 0xfe, 'a', 'b', 'c'};
	Check(!mxl::Inflate(badlen, sizeof(badlen), out, 3, err), "a stored block with a bad NLEN is refused");
}

// docs/launcher.md "Install D2RLoader": which manifests are usable, where the ZIP's entries go, when it is refused.
void TestLoaderPackage() {
	mxl::Manifest m;
	std::string err;
	Check(mxl::ParseManifest(ManifestText(F("a.txt", H1)), m, err), "manifest with a d2rloader block");
	Check(mxl::LoaderPackageUsable(m.d2rloader, err), ("the pinned package is usable: " + err).c_str());
	Check(mxl::LoaderZipName(m.d2rloader.url) == "D2RLoader-1.3.1-beta.zip", "zip name from the url");
	Check(m.d2rloader.sha256 == "9286c6b5bff7f1043658411dbea305faa9698b6a455e6441668fc6d02c22aad7", "sha256 lower-cased");
	auto refused = [&](void (*edit)(mxl::Manifest::Loader&), const char* field, const char* what) {
		mxl::Manifest::Loader l = m.d2rloader;
		edit(l);
		std::string e;
		Check(!mxl::LoaderPackageUsable(l, e) && e.find(field) != std::string::npos, what);
	};
	refused([](mxl::Manifest::Loader& l) { l.version.clear(); }, "d2rloader.version", "no version");
	refused([](mxl::Manifest::Loader& l) { l.url.clear(); }, "d2rloader.url", "no url");
	refused([](mxl::Manifest::Loader& l) { l.sha256.clear(); }, "d2rloader.sha256", "no sha256");
	refused([](mxl::Manifest::Loader& l) { l.sha256 = std::string(63, 'a') + "g"; }, "d2rloader.sha256", "a sha256 that is not hex");
	refused([](mxl::Manifest::Loader& l) { l.size = 0; }, "d2rloader.size", "no size");
	refused([](mxl::Manifest::Loader& l) { l.size = mxl::LoaderMaxSize + 1; }, "d2rloader.size", "a size too large");
	refused([](mxl::Manifest::Loader& l) { l.url = "http://d2rloader.net/download/D2RLoader-1.3.1-beta.zip"; }, "https", "plain http");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://example.com/download/D2RLoader-1.3.1-beta.zip"; }, "d2rloader.net", "another host");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://d2rloader.net.example.com/D2RLoader.zip"; }, "d2rloader.net", "a look-alike host");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://evild2rloader.net/D2RLoader.zip"; }, "d2rloader.net", "a host ending in the name");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://d2rloader.net/download.html"; }, ".zip", "a page, not a zip");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://d2rloader.net/download/"; }, ".zip", "no file name");
	refused([](mxl::Manifest::Loader& l) { l.url = "http://files.wyrd.games/mxl2012/launcher/d2rloader/D2RLoader-1.3.1-beta.zip"; }, "https", "our host, plain http");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://evil." "files.wyrd.games/D2RLoader-1.3.1-beta.zip"; }, "files.wyrd.games", "a subdomain of our host");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://files.wyrd.games.example.com/D2RLoader-1.3.1-beta.zip"; }, "dl.wyrd.games", "a look-alike of our host");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://evil" "files.wyrd.games/D2RLoader-1.3.1-beta.zip"; }, "files.wyrd.games", "a host ending in our name");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://wyrd.games/D2RLoader-1.3.1-beta.zip"; }, "files.wyrd.games", "our parent domain");
	refused([](mxl::Manifest::Loader& l) { l.url = "https://files.wyrd.games/mxl2012/launcher/d2rloader/"; }, ".zip", "our host, no file name");
	for (const char* url : {"https://files.wyrd.games/mxl2012/launcher/d2rloader/D2RLoader-1.3.1-beta.zip",
	                        "https://DL.wyrd.games/mxl2012/launcher/d2rloader/D2RLoader-1.3.1-beta.zip",
	                        "https://d2rloader.net/download/D2RLoader-1.3.1-beta.zip"}) {
		mxl::Manifest::Loader l = m.d2rloader;
		l.url = url;
		Check(mxl::LoaderPackageUsable(l, err) && mxl::LoaderZipName(l.url) == "D2RLoader-1.3.1-beta.zip", url);
	}
	{
		mxl::Manifest::Loader l = m.d2rloader;
		l.url = "https://dl.d2rloader.net/x/D2RLoader-1.3.2.zip?v=2";
		Check(mxl::LoaderPackageUsable(l, err) && mxl::LoaderZipName(l.url) == "D2RLoader-1.3.2.zip", "a subdomain and a query");
	}
	{  // a manifest without the block (an old release) parses; the package is not usable
		mxl::Manifest old;
		std::string text = ManifestText(F("a.txt", H1));
		size_t a = text.find("\"d2rloader\""), b = text.find("},", a);
		Check(a != std::string::npos && mxl::ParseManifest(text.erase(a, b + 2 - a), old, err), "manifest without d2rloader parses");
		Check(!mxl::LoaderPackageUsable(old.d2rloader, err) && err.find("d2rloader.version") != std::string::npos, "missing block: not usable");
	}

	auto entry = [](const std::string& name) {
		mxl::ZipEntry e;
		e.name = name;
		return e;
	};
	std::vector<mxl::ZipEntry> real = {entry("mods/"), entry("d2rloader/"), entry("d2rloader/config/"), entry("d2rloader/plugins/"),
	                                   entry("D2RLoader.exe"), entry("D2RCore.dll"), entry("d2rloader.mpq"), entry("d2rloader/config/d2rloader.toml")};
	std::vector<mxl::LoaderTarget> plan;
	Check(mxl::PlanLoaderInstall(real, plan, err) && plan.size() == real.size(), ("the official layout is accepted: " + err).c_str());
	size_t kept = 0, dirs = 0;
	for (const auto& t : plan) {
		kept += t.keepExisting;
		dirs += t.dir;
	}
	Check(kept == 1 && plan.back().keepExisting && plan.back().path == "d2rloader/config/d2rloader.toml", "the player's config is kept");
	Check(dirs == 4 && plan[0].path == "mods" && plan[0].dir, "folders without their '/'");
	auto planRefused = [&](const std::string& name, const char* what) {
		std::vector<mxl::ZipEntry> z = real;
		z.push_back(entry(name));
		std::vector<mxl::LoaderTarget> p;
		std::string e;
		Check(!mxl::PlanLoaderInstall(z, p, e) && !e.empty() && p.empty(), what);
	};
	planRefused("D2R.exe", "D2R's own exe is never replaced");
	planRefused("Data/global/excel/armor.txt", "D2R's Data folder is never written");
	planRefused("mods/mxl2012/modinfo.json", "a file inside mods is never written");
	planRefused("../D2RLoader.exe", "a path leaving the D2R folder");
	planRefused("d2rloader/../../x.dll", "a .. inside the path");
	planRefused("C:/Windows/D2RLoader.exe", "a drive");
	planRefused("/D2RLoader.dll", "an absolute path");
	planRefused("d2rloader\\plugins\\x.dll", "a backslash");
	planRefused("d2rloader/AUX", "a device name");
	planRefused("D2RLOADER.EXE", "a duplicate (case-insensitive)");
	planRefused("readme.txt", "an unknown top-level file");
	{
		std::vector<mxl::ZipEntry> z = {entry("d2rloader/"), entry("D2RCore.dll")};
		Check(!mxl::PlanLoaderInstall(z, plan, err) && err.find("D2RLoader.exe") != std::string::npos, "a ZIP without D2RLoader.exe");
	}

	Check(mxl::LoaderRunningRefusal({}, R"(C:\Games\D2R)").empty(), "nothing running: no refusal");
	std::string r = mxl::LoaderRunningRefusal({R"(C:\Games\D2R\D2RLoader.exe)", R"(C:\Games\D2R\D2R.exe)"}, R"(C:\Games\D2R)");
	Check(r.rfind("D2RLoader.exe is running from C:\\Games\\D2R.", 0) == 0 && r.find("Close D2RLoader and the game") != std::string::npos,
	      "D2RLoader running: refused with its name and folder");
	Check(mxl::LoaderRunningRefusal({"D2R.exe"}, "D:/D2R").rfind("D2R.exe is running from D:/D2R.", 0) == 0, "D2R running: refused");
}

}  // namespace

void TestSaveCopies() {
	for (const char* n : {"SharedStashSoftCoreV2.d2i", "ModernSharedStashSoftCoreV2.d2i", "SharedStashHardCoreV2.D2I", "Hero.d2s", "Hero.d2rl"})
		Check(mxl::IsSaveCopyFile(n), (std::string("copied: ") + n).c_str());
	for (const char* n : {"Hero.key", "Hero.ma0", "Hero.map", "Hero.ctlo", "Settings.json", "lootfilter.json", ".d2i", "sub/Hero.d2s",
	                      "sub\\Hero.d2i", "Hero.d2s.bak"})
		Check(!mxl::IsSaveCopyFile(n), (std::string("not copied: ") + n).c_str());
	Check(mxl::SaveCopyFolderName("20261105-010203", "0.1.10", "0.1.11") == "20261105-010203 0.1.10 to 0.1.11", "copy folder name");
	Check(mxl::SaveCopyFolderName("20261105-010203", "", "0.1.11") == "20261105-010203 none to 0.1.11", "first install");
	Check(mxl::SaveCopyFolderName("20261105-010203", "a/b\\c:d", "0.1.11") == "20261105-010203 a_b_c_d to 0.1.11", "unsafe characters");
	std::vector<std::string> folders;
	for (int i = 1; i <= 12; ++i) {
		char b[64];
		std::snprintf(b, sizeof b, "202611%02d-120000 0.1.%d to 0.1.%d", i, i, i + 1);
		folders.push_back(b);
	}
	folders.push_back("my notes");
	folders.push_back("2026-not-a-stamp");
	auto gone = mxl::SaveCopiesToRemove(folders);
	Check(gone.size() == 2 && gone[0].rfind("20261101-", 0) == 0 && gone[1].rfind("20261102-", 0) == 0, "the two oldest of 12 go, 10 stay");
	Check(mxl::SaveCopiesToRemove(folders, 20).empty(), "nothing goes when fewer than keep");
	Check(mxl::SaveCopiesToRemove({"my notes", "x"}, 0).empty(), "folders without a stamp are never removed");
	// docs/launcher.md "Uninstall and cleanup": what the cleanup leaves in the data folder
	for (const char* n : {"save-copies", "Save-Copies", "removed", "REMOVED"})
		Check(mxl::KeptOnCleanup(n), (std::string("kept on cleanup: ") + n).c_str());
	for (const char* n : {"launcher.json", "launcher.log", "launcher.log.old", "download", "loader-staging", "removed.txt", "save-copies2", ""})
		Check(!mxl::KeptOnCleanup(n), (std::string("removed on cleanup: ") + n).c_str());
}

int main() {
	TestSha256();
	TestJson();
	TestSafePath();
	TestManifest();
	TestHosting();
	TestPlan();
	TestPlanPlayerPlugins();
	TestVersions();
	TestDetect();
	TestPaths();
	TestSevenZip();
	TestCoexist();
	TestGameProcessName();
	TestToml();
	TestSaveFormat();
	TestStatRangesMigration();
	TestModConfigKeys();
	TestSharedTabsMin();
	TestSaveCopies();
	TestEnvironment();
	TestPlay();
	TestWindowClose();
	TestSvg();
	TestZip();
	TestLoaderPackage();
	std::printf("%d checks, %d failures\n", checks, failures);
	return failures ? 1 : 0;
}
