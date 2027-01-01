package com.ardia.browser

internal class PageAppLinks(
    private val clock: () -> Long,
    private val clientRedirectWindowMillis: Long = DEFAULT_CLIENT_REDIRECT_WINDOW_MILLIS,
    private val pendingRedirectWindowMillis: Long = DEFAULT_PENDING_REDIRECT_WINDOW_MILLIS,
) {
    private enum class Phase {
        Idle,
        Pending,
        Committed,
    }

    private var phase = Phase.Idle
    private var originHost: String? = null
    private var fromNewTab = false
    private var awaitingInitialPopupRequest = false
    private var startedAt = 0L
    private var committedAt = 0L

    fun startedFromPopup(openerHost: String?) {
        phase = Phase.Pending
        originHost = openerHost
        fromNewTab = true
        awaitingInitialPopupRequest = true
        startedAt = clock()
        committedAt = 0L
    }

    fun canTryApp(url: String, currentHost: String?, isRedirect: Boolean, hasGesture: Boolean): Boolean {
        if (hasGesture && !isRedirect) {
            if (isInitialPopupRequest()) {
                return !ExternalLinks.isSameSite(url, originHost) && ExternalLinks.triesAppFirst(url, originHost)
            }
            return ExternalLinks.triesAppFirst(url, currentHost)
        }
        if (!isActiveChain(isRedirect)) return false
        if (fromNewTab && ExternalLinks.isSameSite(url, originHost)) return false
        return ExternalLinks.triesAppFirst(url, originHost) && ExternalLinks.triesAppFirst(url, currentHost)
    }

    fun navigationAllowed(currentHost: String?, isRedirect: Boolean, hasGesture: Boolean) {
        if (hasGesture && !isRedirect) {
            if (isInitialPopupRequest()) {
                awaitingInitialPopupRequest = false
                phase = Phase.Pending
                startedAt = clock()
                committedAt = 0L
                return
            }
            awaitingInitialPopupRequest = false
            phase = Phase.Pending
            originHost = currentHost
            fromNewTab = false
            startedAt = clock()
            committedAt = 0L
            return
        }
        awaitingInitialPopupRequest = false
        if (isActiveChain(isRedirect)) {
            phase = Phase.Pending
            startedAt = clock()
            committedAt = 0L
        } else {
            reset()
        }
    }

    fun committed(url: String, isReload: Boolean = false) {
        if (isReload) {
            reset()
            return
        }
        if (!BrowserUrl.isWeb(url)) return
        awaitingInitialPopupRequest = false
        when (phase) {
            Phase.Idle -> Unit
            Phase.Pending -> {
                if (clock() - startedAt in 0 until pendingRedirectWindowMillis) {
                    phase = Phase.Committed
                    committedAt = clock()
                } else {
                    reset()
                }
            }
            Phase.Committed -> {
                if (clock() - committedAt !in 0 until clientRedirectWindowMillis) reset()
            }
        }
    }

    fun opened() = reset()

    fun reset() {
        phase = Phase.Idle
        originHost = null
        fromNewTab = false
        awaitingInitialPopupRequest = false
        startedAt = 0L
        committedAt = 0L
    }

    private fun isInitialPopupRequest(): Boolean =
        awaitingInitialPopupRequest && fromNewTab && phase == Phase.Pending && isActiveChain(isRedirect = false)

    private fun isActiveChain(isRedirect: Boolean): Boolean = when (phase) {
        Phase.Idle -> false
        Phase.Pending -> {
            val window = if (isRedirect) pendingRedirectWindowMillis else clientRedirectWindowMillis
            clock() - startedAt in 0 until window
        }
        Phase.Committed -> clock() - committedAt in 0 until clientRedirectWindowMillis
    }

    companion object {
        const val DEFAULT_CLIENT_REDIRECT_WINDOW_MILLIS = 1500L
        const val DEFAULT_PENDING_REDIRECT_WINDOW_MILLIS = 10_000L
    }
}
