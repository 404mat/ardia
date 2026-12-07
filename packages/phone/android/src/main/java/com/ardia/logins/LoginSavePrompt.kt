package com.ardia.logins

import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.PopupMenu
import android.widget.TextView
import com.ardia.browser.R
import kotlin.math.roundToInt

class LoginSavePrompt {
    private var shownAsk: PageLoginSaves.Ask? = null
    private var container: ViewGroup? = null
    var view: View? = null
        private set

    fun update(parent: ViewGroup?, logins: PageLogins?, ask: PageLoginSaves.Ask?, onLayoutNeeded: () -> Unit) {
        if (shownAsk === ask && view != null) return
        val previous = view
        shownAsk = null
        view = null
        if (previous != null) {
            (previous.parent as? ViewGroup)?.removeView(previous)
        }
        container = parent
        if (ask == null || logins == null || parent == null) {
            onLayoutNeeded()
            return
        }
        val pill = buildPill(parent.context, ask) { answer ->
            if (shownAsk === ask) {
                shownAsk = null
                val removing = view
                view = null
                if (removing != null) (removing.parent as? ViewGroup)?.removeView(removing)
                onLayoutNeeded()
            }
            logins.answerSave(ask, answer)
        }
        shownAsk = ask
        view = pill
        parent.addView(pill, ViewGroup.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        pill.bringToFront()
        onLayoutNeeded()
        val density = parent.resources.displayMetrics.density
        pill.alpha = 0f
        pill.translationY = 14f * density
        pill.animate().alpha(1f).translationY(0f).setDuration(200).start()
        logins.saveShown(ask)
    }

    private fun buildPill(context: Context, ask: PageLoginSaves.Ask, answered: (SaveAnswer) -> Unit): View {
        val density = context.resources.displayMetrics.density
        val dp = { value: Float -> (value * density).roundToInt() }
        var done = false
        val answer = { choice: SaveAnswer ->
            if (!done) {
                done = true
                answered(choice)
            }
        }
        val update = ask.kind == SaveKind.UPDATE
        val title = context.getString(if (update) R.string.ardia_logins_update_title else R.string.ardia_logins_save_title)
        val user = LoginOrigin.shown(ask.username).ifEmpty { context.getString(R.string.ardia_logins_no_username) }
        val host = shortHost(ask.origin)
        val confirm = context.getString(if (update) R.string.ardia_logins_update else R.string.ardia_logins_save)

        val root = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            background = LoginOfferPill.surfaceBackground(context, 26f)
            elevation = 14f * density
            setPadding(dp(14f), dp(10f), dp(8f), dp(10f))
            isClickable = true
        }

        val icon = ImageView(context).apply {
            setImageDrawable(LoginOfferPill.keyDrawable(LoginOfferPill.accentColor(context), dp(18f)))
            contentDescription = null
        }
        root.addView(icon, LinearLayout.LayoutParams(dp(18f), dp(18f)).apply { marginEnd = dp(10f) })

        val textColumn = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
        }
        val titleView = TextView(context).apply {
            text = title
            setTextColor(LoginOfferPill.primaryInk(context))
            textSize = 14f
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.END
        }
        val subtitleView = TextView(context).apply {
            text = "$user · $host"
            setTextColor(LoginOfferPill.secondaryInk(context))
            textSize = 12f
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.MIDDLE
        }
        textColumn.addView(titleView)
        textColumn.addView(subtitleView)
        root.addView(textColumn, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply { marginEnd = dp(8f) })

        val saveButton = TextView(context).apply {
            text = confirm
            contentDescription = confirm
            setTextColor(Color.WHITE)
            textSize = 13f
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            gravity = Gravity.CENTER
            minHeight = dp(32f)
            setPadding(dp(14f), dp(6f), dp(14f), dp(6f))
            background = GradientDrawable().apply {
                cornerRadius = 16f * density
                setColor(LoginOfferPill.accentColor(context))
            }
            isClickable = true
            isFocusable = true
            setOnClickListener { answer(SaveAnswer.SAVE) }
        }
        root.addView(saveButton, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { marginEnd = dp(2f) })

        if (!update) {
            val moreButton = ImageButton(context).apply {
                setImageDrawable(LoginOfferPill.moreDrawable(LoginOfferPill.secondaryInk(context), dp(18f)))
                background = null
                contentDescription = context.getString(R.string.ardia_logins_more)
                setPadding(dp(6f), dp(6f), dp(6f), dp(6f))
                setOnClickListener { anchor ->
                    val menu = PopupMenu(context, anchor)
                    menu.menu.add(0, 1, 0, context.getString(R.string.ardia_logins_never))
                    menu.menu.add(0, 2, 1, context.getString(R.string.ardia_logins_not_now))
                    menu.setOnMenuItemClickListener { item ->
                        when (item.itemId) {
                            1 -> answer(SaveAnswer.NEVER)
                            2 -> answer(SaveAnswer.NOT_NOW)
                        }
                        true
                    }
                    menu.show()
                }
            }
            root.addView(moreButton, LinearLayout.LayoutParams(dp(32f), dp(32f)))
        }

        val closeButton = ImageButton(context).apply {
            setImageDrawable(LoginOfferPill.closeDrawable(LoginOfferPill.secondaryInk(context), dp(16f)))
            background = null
            contentDescription = context.getString(R.string.ardia_logins_not_now)
            setPadding(dp(6f), dp(6f), dp(6f), dp(6f))
            setOnClickListener { answer(SaveAnswer.NOT_NOW) }
        }
        root.addView(closeButton, LinearLayout.LayoutParams(dp(32f), dp(32f)))

        LoginOfferPill.attachSwipeDismiss(root) { answer(SaveAnswer.NOT_NOW) }
        return root
    }

    private fun shortHost(origin: String): String {
        val uri = runCatching { Uri.parse(origin) }.getOrNull() ?: return origin
        val host = uri.host ?: return origin
        return if (uri.port > 0) "$host:${uri.port}" else host
    }
}
