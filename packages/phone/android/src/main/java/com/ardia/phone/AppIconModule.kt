package com.ardia.phone

import android.app.Activity
import android.app.ActivityManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.os.Build
import expo.modules.kotlin.exception.CodedException
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import kotlin.concurrent.thread

class AppIconModule : Module() {
    private val switching = Any()

    private val context: Context get() = appContext.reactContext ?: throw CodedException("ERR_NO_CONTEXT", "The app context is gone", null)

    override fun definition() = ModuleDefinition {
        Name("ArdiaPhoneAppIcon")

        AsyncFunction("choices") { -> AppIconChoices.choices(AppIcons.aliases(context)) }

        AsyncFunction("current") { -> AppIconChoices.currentId(AppIcons.enabledAliases(context)) }

        AsyncFunction("choose") { id: String ->
            val context = context
            val chosen = synchronized(switching) {
                val aliases = AppIcons.aliases(context)
                val switch = AppIconChoices.switchTo(id, aliases) ?: throw CodedException("ERR_UNKNOWN_ICON", "This build offers no such app icon", null)
                if (switch.changesNothing) return@AsyncFunction id
                try {
                    AppIcons.apply(context, switch)
                } catch (refused: RuntimeException) {
                    throw CodedException("ERR_ICON_NOT_CHANGED", "Android didn't switch the app icon", refused)
                }
                aliases.first { it.id == id }
            }
            appContext.currentActivity?.let { activity -> activity.runOnUiThread { AppIcons.showInRecents(activity, chosen) } }
            id
        }
    }
}

object AppIcons {
    fun aliases(context: Context): List<AppIconAlias> {
        val enabled = launcherActivities(context, 0).map { it.name }.toSet()
        return launcherActivities(context, PackageManager.MATCH_DISABLED_COMPONENTS).mapNotNull { info -> alias(info, info.name in enabled) }
    }

    fun enabledAliases(context: Context): List<AppIconAlias> = launcherActivities(context, 0).mapNotNull { info -> alias(info, true) }

    fun apply(context: Context, switch: AppIconSwitch) {
        val packageManager = context.packageManager
        val states = listOfNotNull(switch.enable?.let { it to PackageManager.COMPONENT_ENABLED_STATE_ENABLED }) +
            switch.disable.map { it to PackageManager.COMPONENT_ENABLED_STATE_DISABLED }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            packageManager.setComponentEnabledSettings(states.map { (name, state) -> PackageManager.ComponentEnabledSetting(ComponentName(context.packageName, name), state, PackageManager.DONT_KILL_APP) })
            return
        }
        for ((name, state) in states) packageManager.setComponentEnabledSetting(ComponentName(context.packageName, name), state, PackageManager.DONT_KILL_APP)
    }

    fun markTask(activity: Activity) {
        val context = activity.applicationContext
        thread(name = "ArdiaAppIcon", isDaemon = true) {
            val alias = runCatching { AppIconChoices.current(enabledAliases(context)) }.getOrNull()
            if (alias == null || alias.id == AppIconChoices.DEFAULT) return@thread
            activity.runOnUiThread { showInRecents(activity, alias) }
        }
    }

    fun showInRecents(activity: Activity, alias: AppIconAlias) {
        if (alias.iconResource == 0 || activity.isFinishing || activity.isDestroyed) return
        val description = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            ActivityManager.TaskDescription.Builder().setIcon(alias.iconResource).build()
        } else {
            @Suppress("DEPRECATION")
            ActivityManager.TaskDescription(null, alias.iconResource)
        }
        runCatching { activity.setTaskDescription(description) }
    }

    private fun alias(info: ActivityInfo, enabled: Boolean): AppIconAlias? {
        val id = info.metaData?.getString(AppIconChoices.META_DATA) ?: return null
        return AppIconAlias(id, info.name, enabled, info.iconResource)
    }

    private fun launcherActivities(context: Context, flags: Int): List<ActivityInfo> {
        val launcher = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(context.packageName)
        val all = flags or PackageManager.GET_META_DATA
        val found = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            context.packageManager.queryIntentActivities(launcher, PackageManager.ResolveInfoFlags.of(all.toLong()))
        } else {
            @Suppress("DEPRECATION")
            context.packageManager.queryIntentActivities(launcher, all)
        }
        return found.mapNotNull { it.activityInfo }.filter { it.packageName == context.packageName }
    }
}
