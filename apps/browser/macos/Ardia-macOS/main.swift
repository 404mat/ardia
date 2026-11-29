import AppKit
import ArdiaCore
import ArdiaShell
import ArdiaSync

ArdiaHost.markMainStarted()

let config = LaunchConfig.shared
if config.refusedDataDirectory {
  WebUIShellLaunch.routeIfRequested(config)
  exit(1)
}
if config.prewarm { exit(0) }
WebUIShellLaunch.routeIfRequested(config)
if !config.recheckDataDirectory() { exit(1) }

LegacyMigration.moveToNewName()

let scratch = config.dataDirectory.map {
  LegacyMigration.ScratchInstance(
    dataDirectory: $0, legacySource: config.testValue("legacySource"), crashAfter: config.testValue("legacyCrashAfter"))
}
if !LegacyMigration.runAtLaunch(scratch: scratch) { exit(0) }

exit(ArdiaHost.run(argc: CommandLine.argc, argv: CommandLine.unsafeArgv) { AppDelegate() })
