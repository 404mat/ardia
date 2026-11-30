#include "launch_args.h"

#include <filesystem>
#include <string>
#include <vector>

#include "check.h"

namespace {

std::vector<std::string> Build(std::vector<const char*> argv, const char* data, const char* background,
                               const char* home = "/Users/tester", const char* account_home = nullptr) {
  ArdiaLaunchStorage storage;
  std::vector<const char*> out(argv.size() + kArdiaLaunchExtraArgs + 1, nullptr);
  const int count = ArdiaBuildLaunchArgs(static_cast<int>(argv.size()), argv.data(), data, home, account_home, background,
                                         &storage, out.data());
  if (count == kArdiaLaunchRefused) return {"refused"};
  return std::vector<std::string>(out.begin(), out.begin() + count);
}

bool IsRefusal(const std::vector<std::string>& args) {
  return args.size() == 1 && args[0] == "refused";
}

bool Refused(const std::string& data, const std::string& home) {
  return IsRefusal(Build({"Ardia"}, data.c_str(), nullptr, home.c_str()));
}

namespace fs = std::filesystem;

struct Home {
  std::string path;
  bool folds_case = true;

  Home() {
    const char* temporary = std::getenv("TMPDIR");
    std::string pattern = std::string(temporary && *temporary ? temporary : "/tmp") + "/ardia-launch-args-XXXXXX";
    path = mkdtemp(pattern.data());
#ifdef _PC_CASE_SENSITIVE
    folds_case = pathconf(path.c_str(), _PC_CASE_SENSITIVE) != 1;
#else
    folds_case = false;
#endif
    const std::string support = path + "/Library/Application Support/";
    fs::create_directories(support + "com.ardia.browser/Chromium/Default");
    fs::create_directories(support + "Ardia");
    fs::create_directories(support + "com.netnyahoo.browser");
    fs::create_directories(path + "/external-engine/Default");
    fs::create_directories(path + "/scratch/plain");
    fs::create_directory_symlink(path + "/external-engine", support + "com.netnyahoo.browser/Chromium");
    fs::create_directory_symlink(support + "com.ardia.browser", path + "/scratch/live-link");
    fs::create_directory_symlink(support + "com.netnyahoo.browser", path + "/scratch/legacy-link");
    fs::create_directory_symlink(path + "/external-engine", path + "/scratch/external-link");
    fs::create_directory_symlink(support, path + "/scratch/support-link");
    fs::create_directories(path + "/scratch/engine-link");
    fs::create_directory_symlink(support + "com.ardia.browser/Chromium", path + "/scratch/engine-link/Chromium");
    fs::create_directories(path + "/scratch/child/Chromium");
    fs::create_directory_symlink(support + "com.ardia.browser/Chromium/Default", path + "/scratch/child/Chromium/Default");
    fs::create_directories(path + "/scratch/child-top");
    fs::create_directory_symlink(support + "Ardia", path + "/scratch/child-top/Preferences");
    fs::create_directories(path + "/scratch/child-safe/Chromium");
    fs::create_directory_symlink(path + "/scratch/plain", path + "/scratch/child-safe/Chromium/Default");
    fs::create_directories(path + "/bare");
    fs::create_directories(path + "/scratch/dangling");
    fs::create_symlink(support + "com.ardia.browser/never-made", path + "/scratch/dangling/Preferences");
    fs::create_directories(path + "/scratch/dangling-engine/Chromium");
    fs::create_symlink(support + "Ardia/Default-later", path + "/scratch/dangling-engine/Chromium/Default");
    fs::create_directories(path + "/scratch/dangling-relative");
    fs::create_symlink("../../Library/Application Support/com.ardia.browser/never-made", path + "/scratch/dangling-relative/Cookies");
    fs::create_symlink(support + "com.ardia.browser/made-later", path + "/scratch/dangling-leaf");
    fs::create_symlink(path + "/scratch/dangling-leaf", path + "/scratch/dangling-chain");
    fs::create_symlink(path + "/scratch/loop-b", path + "/scratch/loop-a");
    fs::create_symlink(path + "/scratch/loop-a", path + "/scratch/loop-b");
    fs::create_directories(path + "/scratch/dangling-safe");
    fs::create_symlink(path + "/scratch/never-made", path + "/scratch/dangling-safe/Preferences");
  }

  ~Home() { fs::remove_all(path); }

  std::string In(const std::string& relative) const { return path + "/" + relative; }
};

bool Has(const std::vector<std::string>& args, const std::string& value) {
  for (const std::string& arg : args) {
    if (arg == value) return true;
  }
  return false;
}

}

TEST(background_environment_alone_adds_the_switch) {
  const auto args = Build({"Ardia"}, nullptr, "1");
  CHECK(Has(args, "--ardia-background"));
  CHECK(Has(Build({"Ardia"}, nullptr, "true"), "--ardia-background"));
}

TEST(background_is_not_added_twice_or_for_other_values) {
  const auto twice = Build({"Ardia", "--ardia-background"}, nullptr, "1");
  int count = 0;
  for (const std::string& arg : twice) count += arg == "--ardia-background";
  CHECK(count == 1);
  for (const char* value : {"", "0", "false", "yes", "TRUE"}) {
    CHECK(!Has(Build({"Ardia"}, nullptr, value), "--ardia-background"));
  }
  CHECK(!Has(Build({"Ardia"}, nullptr, nullptr), "--ardia-background"));
}

TEST(child_processes_are_left_alone) {
  const auto args = Build({"Ardia Helper", "--type=renderer"}, "/tmp/data", "1");
  CHECK(args.size() == 2);
}

TEST(data_dir_adds_profile_switches_and_the_shell) {
  const auto args = Build({"Ardia"}, "/tmp/data", nullptr);
  CHECK(Has(args, "--user-data-dir=/tmp/data/Chromium"));
  CHECK(Has(args, "--ardia-data-dir=/tmp/data"));
  CHECK(Has(args, "--use-mock-keychain"));
  CHECK(Has(args, "--ardia-shell=webui"));
  CHECK(!Has(Build({"Ardia", "--ardia-shell=native"}, "/tmp/data", nullptr), "--ardia-shell=webui"));
  CHECK(!Has(Build({"Ardia", "--user-data-dir=/x"}, "/tmp/data", nullptr), "--ardia-data-dir=/tmp/data"));
}

TEST(missing_data_dir_falls_back_to_the_dev_profile) {
  const std::string dev = "/Users/tester/Library/Application Support/Ardia WebUI Dev";
  for (const char* data : {static_cast<const char*>(nullptr), ""}) {
    const auto args = Build({"Ardia"}, data, nullptr);
    CHECK(Has(args, "--user-data-dir=" + dev + "/Chromium"));
    CHECK(Has(args, "--ardia-data-dir=" + dev));
    CHECK(Has(args, "--use-mock-keychain"));
    CHECK(Has(args, "--ardia-shell=webui"));
    for (const std::string& arg : args) CHECK(arg.find("com.ardia.browser") == std::string::npos);
  }
}

TEST(the_shell_is_always_webui_unless_asked) {
  CHECK(Has(Build({"Ardia", "--user-data-dir=/x"}, nullptr, nullptr), "--ardia-shell=webui"));
  CHECK(Has(Build({"Ardia"}, nullptr, nullptr, nullptr), "--ardia-shell=webui"));
  CHECK(!Has(Build({"Ardia", "--ardia-shell=native"}, nullptr, nullptr), "--ardia-shell=webui"));
  CHECK(!Has(Build({"Ardia Helper", "--type=gpu-process"}, nullptr, nullptr), "--ardia-shell=webui"));
}

TEST(injected_switches_stay_before_the_argument_terminator) {
  const auto args = Build({"Ardia", "--enable-logging", "--", "https://example.com", "--user-data-dir=/x"}, nullptr, "1");
  std::size_t terminator = args.size();
  for (std::size_t i = 0; i < args.size(); ++i) {
    if (args[i] == "--") terminator = i;
  }
  CHECK(terminator < args.size());
  CHECK(args[terminator + 1] == "https://example.com");
  CHECK(args[terminator + 2] == "--user-data-dir=/x");
  CHECK(args.size() == terminator + 3);
  for (const char* injected : {"--ardia-shell=webui", "--use-mock-keychain", "--ardia-background"}) {
    bool before = false;
    for (std::size_t i = 0; i < terminator; ++i) before = before || args[i] == injected;
    CHECK(before);
  }
  bool profile = false;
  for (std::size_t i = 0; i < terminator; ++i) profile = profile || args[i].starts_with("--user-data-dir=/Users/tester/");
  CHECK(profile);
  const auto helper = Build({"Ardia Helper", "--type=renderer", "--", "x"}, nullptr, nullptr);
  CHECK(helper.size() == 4 && helper[2] == "--" && helper[3] == "x");
}

TEST(hostile_sinks) {
  const std::string huge(10000, 'a');
  const auto args = Build({"Ardia"}, huge.c_str(), "1");
  CHECK(Has(args, "--ardia-data-dir=/Users/tester/Library/Application Support/Ardia WebUI Dev"));
  CHECK(Has(args, "--ardia-background"));
  const auto nowhere = Build({"Ardia"}, "", nullptr, "");
  CHECK(!Has(nowhere, "--use-mock-keychain"));
  CHECK(Has(nowhere, "--ardia-shell=webui"));
  CHECK(!Has(Build({"Ardia"}, nullptr, nullptr, "relative/home"), "--use-mock-keychain"));
  CHECK(!Has(Build({"Ardia"}, nullptr, nullptr, huge.c_str()), "--use-mock-keychain"));
  const auto all = Build({"Ardia"}, "/tmp/d", "1");
  CHECK(all.size() <= 1 + static_cast<std::size_t>(kArdiaLaunchExtraArgs));
  const auto most = Build({"Ardia"}, nullptr, "1");
  CHECK(most.size() <= 1 + static_cast<std::size_t>(kArdiaLaunchExtraArgs));
}

TEST(live_profiles_are_refused) {
  const Home home;
  const std::string support = "Library/Application Support/";
  std::vector<std::string> live = {
      support + "com.ardia.browser",
      support + "com.ardia.browser/",
      support + "com.ardia.browser/Chromium",
      support + "com.ardia.browser/Chromium/Default",
      support + "com.ardia.browser/not-made-yet/deeper",
      support + "Ardia",
      support + "Ardia/Default",
      support + "com.netnyahoo.browser",
      support + "com.netnyahoo.browser/Chromium/Default",
      support + "./com.ardia.browser/../com.ardia.browser",
      "external-engine",
      "external-engine/Default",
      "external-engine/not-made-yet",
      "scratch/live-link",
      "scratch/live-link/not-made-yet",
      "scratch/legacy-link",
      "scratch/external-link",
      "scratch/support-link/com.ardia.browser",
      "scratch/support-link/Ardia/not-made-yet",
      "scratch/engine-link",
      "scratch/child",
      "scratch/child-top",
      "scratch/missing/../live-link",
  };
  if (home.folds_case) live.push_back("library/application support/COM.ARDIA.BROWSER/x");
  for (const std::string& path : live) {
    if (!Refused(home.In(path), home.path)) std::fprintf(stderr, "accepted %s\n", path.c_str());
    CHECK(Refused(home.In(path), home.path));
  }
  CHECK(Refused(home.In("bare/Library/Application Support/com.ardia.browser/x"), home.In("bare")));
  CHECK(Refused(home.In("bare/Library/Application Support/com.netnyahoo.browser"), home.In("bare")));
  CHECK(Refused(home.In("bare/library/application support/ARDIA"), home.In("bare")) == home.folds_case);
  CHECK(Refused(home.In("scratch/plain"), "relative/home"));
  CHECK(Refused(home.In("scratch/plain"), ""));
}

TEST(scratch_dirs_are_accepted) {
  const Home home;
  std::vector<std::string> safe = {
      "scratch/plain",
      "scratch/fresh",
      "scratch/child-safe",
      "scratch/support-link",
      "scratch/support-link/Ardia WebUI Dev",
      "Library/Application Support/com.ardia.browser-copy",
      "Library/Application Support/Ardia WebUI Dev",
      "external-engine-copy",
  };
  if (!home.folds_case) safe.push_back("library/application support/COM.ARDIA.BROWSER/x");
  for (const std::string& path : safe) {
    const auto args = Build({"Ardia"}, home.In(path).c_str(), nullptr, home.path.c_str());
    if (!Has(args, "--ardia-data-dir=" + home.In(path))) std::fprintf(stderr, "refused %s\n", path.c_str());
    CHECK(Has(args, "--ardia-data-dir=" + home.In(path)));
    CHECK(Has(args, "--use-mock-keychain"));
  }
}

TEST(a_default_dev_profile_linked_into_the_live_one_is_refused) {
  const Home home;
  CHECK(Has(Build({"Ardia"}, nullptr, nullptr, home.path.c_str()), "--ardia-shell=webui"));
  fs::create_directory_symlink(home.In("Library/Application Support/com.ardia.browser"), home.In("Library/Application Support/Ardia WebUI Dev"));
  CHECK(Refused("", home.path));
  const auto helper = Build({"Ardia Helper", "--type=renderer"}, home.In("scratch/live-link").c_str(), nullptr, home.path.c_str());
  CHECK(helper.size() == 2 && helper[1] == "--type=renderer");
  const auto chosen = Build({"Ardia", "--user-data-dir=/x"}, home.In("scratch/plain").c_str(), nullptr, home.path.c_str());
  CHECK(!IsRefusal(chosen) && !Has(chosen, "--use-mock-keychain"));
  CHECK(IsRefusal(Build({"Ardia", "--user-data-dir=/x"}, home.In("scratch/live-link").c_str(), nullptr, home.path.c_str())));
}

TEST(an_explicit_user_data_dir_and_ardia_data_dir_are_checked_too) {
  const Home home;
  const char* h = home.path.c_str();
  const std::string live = home.In("Library/Application Support/com.ardia.browser");
  const std::string scratch = home.In("scratch/plain");
  const std::string user_data = "--user-data-dir=" + scratch + "/Chromium";
  const std::string ardia_data = "--ardia-data-dir=" + scratch;
  const auto launch = Build({"Ardia", "--ardia-shell=webui", user_data.c_str(), ardia_data.c_str(), "--use-mock-keychain"},
                            scratch.c_str(), "1", h);
  CHECK(!IsRefusal(launch));
  CHECK(Has(launch, user_data) && Has(launch, ardia_data));
  for (const std::string& hostile : {"--user-data-dir=" + live + "/Chromium", "--user-data-dir=" + live, "-user-data-dir=" + live,
                                     " --user-data-dir=" + live, "	--USER-DATA-DIR=" + live + " ", "--user-data-dir=" + home.In("scratch/live-link"),
                                     "--user-data-dir=" + home.In("scratch/dangling-leaf"), std::string("--user-data-dir="),
                                     std::string("--user-data-dir"), "--user-data-dir=" + home.In("scratch/loop-a")}) {
    const auto args = Build({"Ardia", hostile.c_str(), ardia_data.c_str()}, scratch.c_str(), nullptr, h);
    if (!IsRefusal(args)) std::fprintf(stderr, "accepted %s\n", hostile.c_str());
    CHECK(IsRefusal(args));
  }
  for (const std::string& hostile : {"--ardia-data-dir=" + live, "-ardia-data-dir=" + live, "  --ardia-data-dir=" + live,
                                     "--ardia-data-dir=" + home.In("scratch/live-link"), "--ardia-data-dir=" + home.In("scratch/dangling"),
                                     std::string("--ardia-data-dir=")}) {
    const auto args = Build({"Ardia", user_data.c_str(), hostile.c_str()}, scratch.c_str(), nullptr, h);
    if (!IsRefusal(args)) std::fprintf(stderr, "accepted %s\n", hostile.c_str());
    CHECK(IsRefusal(args));
    CHECK(IsRefusal(Build({"Ardia", hostile.c_str()}, scratch.c_str(), nullptr, h)));
  }
  CHECK(IsRefusal(Build({"Ardia", user_data.c_str(), ardia_data.c_str()}, live.c_str(), nullptr, h)));
  CHECK(IsRefusal(Build({"Ardia", user_data.c_str()}, home.In("scratch/live-link").c_str(), nullptr, h)));
  const auto after_terminator = Build({"Ardia", user_data.c_str(), "--", ("--user-data-dir=" + live).c_str()}, scratch.c_str(), nullptr, h);
  CHECK(!IsRefusal(after_terminator) && Has(after_terminator, "--user-data-dir=" + live));
  const auto spaced_terminator = Build({"Ardia", user_data.c_str(), " --	", ("--ardia-data-dir=" + live).c_str()}, scratch.c_str(), nullptr, h);
  CHECK(!IsRefusal(spaced_terminator) && spaced_terminator.back() == "--ardia-data-dir=" + live);
  CHECK(spaced_terminator[spaced_terminator.size() - 2] == " --\t");
}

TEST(the_account_home_is_checked_when_home_points_elsewhere) {
  const Home account;
  const Home elsewhere;
  const std::string live = account.In("Library/Application Support/com.ardia.browser");
  CHECK(!Refused(live, elsewhere.path));
  CHECK(IsRefusal(Build({"Ardia"}, live.c_str(), nullptr, elsewhere.path.c_str(), account.path.c_str())));
  CHECK(IsRefusal(Build({"Ardia"}, account.In("scratch/live-link").c_str(), nullptr, elsewhere.path.c_str(), account.path.c_str())));
  CHECK(IsRefusal(Build({"Ardia"}, account.In("Library/Application Support/Ardia/x").c_str(), nullptr, elsewhere.path.c_str(), account.path.c_str())));
  const std::string user_data = "--user-data-dir=" + live + "/Chromium";
  CHECK(IsRefusal(Build({"Ardia", user_data.c_str()}, nullptr, nullptr, elsewhere.path.c_str(), account.path.c_str())));
  CHECK(IsRefusal(Build({"Ardia"}, elsewhere.In("scratch/plain").c_str(), nullptr, elsewhere.path.c_str(), "relative/account")));
  const auto safe = Build({"Ardia"}, elsewhere.In("scratch/plain").c_str(), nullptr, elsewhere.path.c_str(), account.path.c_str());
  CHECK(Has(safe, "--ardia-data-dir=" + elsewhere.In("scratch/plain")));
  CHECK(Has(Build({"Ardia"}, elsewhere.In("scratch/plain").c_str(), nullptr, elsewhere.path.c_str(), elsewhere.path.c_str()),
            "--use-mock-keychain"));
}

TEST(dangling_links_resolve_to_where_they_would_land) {
  const Home home;
  for (const char* path : {"scratch/dangling", "scratch/dangling-engine", "scratch/dangling-relative", "scratch/dangling-leaf",
                           "scratch/dangling-chain", "scratch/dangling-leaf/deeper", "scratch/loop-a", "scratch/loop-a/x"}) {
    if (!Refused(home.In(path), home.path)) std::fprintf(stderr, "accepted %s\n", path);
    CHECK(Refused(home.In(path), home.path));
  }
  CHECK(!Refused(home.In("scratch/dangling-safe"), home.path));
  const std::string support = home.In("Library/Application Support/");
  fs::create_symlink(home.In("engine-made-later"), support + "Ardia/Chromium");
  CHECK(Refused(home.In("engine-made-later"), home.path));
  CHECK(Refused(home.In("engine-made-later/Default"), home.path));
  fs::create_directories(home.In("scratch/points-at-later"));
  fs::create_symlink(home.In("engine-made-later/Default"), home.In("scratch/points-at-later/Default"));
  CHECK(Refused(home.In("scratch/points-at-later"), home.path));
  CHECK(!Refused(home.In("engine-made-later-copy"), home.path));
}

TEST(helper_shortcut_still_checks_dirs_and_rejects_empty_type) {
  const Home home;
  const char* h = home.path.c_str();
  const std::string live = home.In("Library/Application Support/com.ardia.browser");
  const std::string scratch = home.In("scratch/plain");
  const std::string live_user_data = "--user-data-dir=" + live + "/Chromium";
  const std::string live_ardia_data = "--ardia-data-dir=" + live;
  CHECK(IsRefusal(Build({"Ardia", "--type=", live_user_data.c_str()}, scratch.c_str(), nullptr, h)));
  CHECK(IsRefusal(Build({"Ardia", "--type="}, live.c_str(), nullptr, h)));
  CHECK(IsRefusal(Build({"Ardia", "--type=renderer", live_user_data.c_str()}, scratch.c_str(), nullptr, h)));
  CHECK(IsRefusal(Build({"Ardia", "--type=renderer", live_ardia_data.c_str()}, scratch.c_str(), nullptr, h)));
  const auto empty_type = Build({"Ardia", "--type="}, scratch.c_str(), nullptr, h);
  CHECK(!IsRefusal(empty_type) && Has(empty_type, "--user-data-dir=" + scratch + "/Chromium"));
  const auto real_helper = Build({"Ardia", "--type=renderer"}, scratch.c_str(), nullptr, h);
  CHECK(!IsRefusal(real_helper) && !Has(real_helper, "--ardia-shell=webui"));
}

TEST(mixed_case_user_data_dir_still_injects_scratch_defaults) {
  const Home home;
  const char* h = home.path.c_str();
  const std::string scratch = home.In("scratch/plain");
  const std::string mixed = "--USER-DATA-DIR=" + scratch + "/other";
  const auto args = Build({"Ardia", mixed.c_str()}, scratch.c_str(), nullptr, h);
  CHECK(!IsRefusal(args));
  CHECK(Has(args, "--user-data-dir=" + scratch + "/Chromium"));
  CHECK(Has(args, "--use-mock-keychain"));
}

int main(int argc, char** argv) {
  return ardia_mac_test::RunAll(argc, argv);
}
