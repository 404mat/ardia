package com.ardia.logins

import android.content.Context
import android.content.res.Configuration
import android.graphics.Canvas
import android.graphics.ColorFilter
import android.graphics.Paint
import android.graphics.Path
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.Drawable
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.widget.TextView
import androidx.core.view.AccessibilityDelegateCompat
import androidx.core.view.ViewCompat
import androidx.core.view.accessibility.AccessibilityNodeInfoCompat
import com.ardia.browser.R
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt

object LoginOfferPill {
    fun isDark(context: Context): Boolean =
        (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES

    fun surfaceBackground(context: Context, radiusDp: Float): GradientDrawable {
        val density = context.resources.displayMetrics.density
        val dark = isDark(context)
        return GradientDrawable().apply {
            cornerRadius = radiusDp * density
            setColor(if (dark) 0xF21E2024.toInt() else 0xF7FFFFFF.toInt())
            setStroke((1f * density).roundToInt().coerceAtLeast(1), if (dark) 0x29FFFFFF else 0x1A000000)
        }
    }

    fun accentColor(context: Context): Int = if (isDark(context)) 0xFF4C9AFF.toInt() else 0xFF0A7AFF.toInt()

    fun primaryInk(context: Context): Int = if (isDark(context)) 0xFFF5F6F8.toInt() else 0xFF141518.toInt()

    fun secondaryInk(context: Context): Int = if (isDark(context)) 0xFFA2A7B0.toInt() else 0xFF5F6570.toInt()

    fun create(context: Context, minWidthDp: Float, heightDp: Float, elevationDp: Float): TextView {
        val density = context.resources.displayMetrics.density
        return TextView(context).apply {
            text = context.getString(R.string.ardia_logins_fill)
            contentDescription = text
            isClickable = true
            isFocusable = true
            isFocusableInTouchMode = false
            isSingleLine = true
            ellipsize = TextUtils.TruncateAt.MIDDLE
            maxWidth = (280 * density).roundToInt()
            minWidth = (minWidthDp * density).roundToInt()
            minHeight = (heightDp * density).roundToInt()
            typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
            textSize = 15f
            gravity = Gravity.CENTER_VERTICAL
            compoundDrawablePadding = (8 * density).roundToInt()
            setPadding((16 * density).roundToInt(), 0, (16 * density).roundToInt(), 0)
            elevation = elevationDp * density
            visibility = View.GONE
            applyTheme(this, showChevron = false)
            ViewCompat.setAccessibilityDelegate(this, object : AccessibilityDelegateCompat() {
                override fun onInitializeAccessibilityNodeInfo(host: View, info: AccessibilityNodeInfoCompat) {
                    super.onInitializeAccessibilityNodeInfo(host, info)
                    info.className = android.widget.Button::class.java.name
                }
            })
        }
    }

    fun bind(chip: TextView, label: String?, count: Int, onTap: () -> Unit, onDismiss: (() -> Unit)? = null) {
        val text = label ?: chip.context.getString(R.string.ardia_logins_fill)
        chip.text = text
        chip.contentDescription = text
        chip.translationY = 0f
        chip.alpha = 1f
        applyTheme(chip, showChevron = count > 1)
        chip.setOnClickListener { onTap() }
        attachSwipeDismiss(chip, onDismiss)
    }

    fun labelFor(context: Context, offer: PageLogins.Offer): String = when {
        offer.count > 1 -> context.getString(R.string.ardia_logins_count, offer.count)
        !offer.singleUsername.isNullOrEmpty() -> offer.singleUsername
        else -> context.getString(R.string.ardia_logins_fill)
    }

    fun applyTheme(chip: TextView, showChevron: Boolean) {
        val context = chip.context
        val density = context.resources.displayMetrics.density
        chip.setTextColor(primaryInk(context))
        chip.background = surfaceBackground(context, 24f)
        val key = keyDrawable(accentColor(context), (16 * density).roundToInt())
        val chevron = if (showChevron) chevronDrawable(secondaryInk(context), (14 * density).roundToInt()) else null
        chip.setCompoundDrawablesRelative(key, null, chevron, null)
    }

    fun attachSwipeDismiss(target: View, onDismiss: (() -> Unit)?) {
        if (onDismiss == null) {
            target.setOnTouchListener(null)
            return
        }
        val slop = ViewConfiguration.get(target.context).scaledTouchSlop.toFloat()
        val density = target.context.resources.displayMetrics.density
        val threshold = 22f * density
        var downY = 0f
        var dragging = false
        target.setOnTouchListener { view, event ->
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downY = event.rawY
                    dragging = false
                    false
                }
                MotionEvent.ACTION_MOVE -> {
                    val dy = event.rawY - downY
                    if (!dragging && dy > slop) dragging = true
                    if (dragging) {
                        val offset = if (dy > 0f) dy else dy * 0.2f
                        view.translationY = offset
                        view.alpha = max(0.35f, 1f - max(0f, dy) / (64f * density))
                        true
                    } else {
                        false
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    if (!dragging) {
                        false
                    } else {
                        val dy = event.rawY - downY
                        dragging = false
                        if (event.actionMasked == MotionEvent.ACTION_UP && dy > threshold) {
                            view.animate().translationY(16f * density).alpha(0f).setDuration(130).withEndAction {
                                view.translationY = 0f
                                view.alpha = 1f
                                onDismiss()
                            }.start()
                        } else {
                            view.animate().translationY(0f).alpha(1f).setDuration(150).start()
                        }
                        true
                    }
                }
                else -> false
            }
        }
    }

    fun keyDrawable(color: Int, sizePx: Int): Drawable = object : Drawable() {
        private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color
            style = Paint.Style.STROKE
            strokeWidth = max(1.8f, sizePx * 0.12f)
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }

        init {
            setBounds(0, 0, sizePx, sizePx)
        }

        override fun getIntrinsicWidth(): Int = sizePx

        override fun getIntrinsicHeight(): Int = sizePx

        override fun draw(canvas: Canvas) {
            val s = sizePx.toFloat()
            val cx = s * 0.32f
            val cy = s * 0.5f
            val r = s * 0.2f
            canvas.drawCircle(cx, cy, r, stroke)
            canvas.drawLine(cx + r, cy, s * 0.88f, cy, stroke)
            canvas.drawLine(s * 0.72f, cy, s * 0.72f, cy + s * 0.17f, stroke)
            canvas.drawLine(s * 0.86f, cy, s * 0.86f, cy + s * 0.14f, stroke)
        }

        override fun setAlpha(alpha: Int) {
            stroke.alpha = alpha
        }

        override fun setColorFilter(colorFilter: ColorFilter?) {
            stroke.colorFilter = colorFilter
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    fun chevronDrawable(color: Int, sizePx: Int): Drawable = object : Drawable() {
        private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color
            style = Paint.Style.STROKE
            strokeWidth = max(1.6f, sizePx * 0.13f)
            strokeCap = Paint.Cap.ROUND
            strokeJoin = Paint.Join.ROUND
        }

        init {
            setBounds(0, 0, sizePx, sizePx)
        }

        override fun getIntrinsicWidth(): Int = sizePx

        override fun getIntrinsicHeight(): Int = sizePx

        override fun draw(canvas: Canvas) {
            val s = sizePx.toFloat()
            val path = Path().apply {
                moveTo(s * 0.22f, s * 0.36f)
                lineTo(s * 0.5f, s * 0.64f)
                lineTo(s * 0.78f, s * 0.36f)
            }
            canvas.drawPath(path, stroke)
        }

        override fun setAlpha(alpha: Int) {
            stroke.alpha = alpha
        }

        override fun setColorFilter(colorFilter: ColorFilter?) {
            stroke.colorFilter = colorFilter
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    fun closeDrawable(color: Int, sizePx: Int): Drawable = object : Drawable() {
        private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color
            style = Paint.Style.STROKE
            strokeWidth = max(1.6f, sizePx * 0.13f)
            strokeCap = Paint.Cap.ROUND
        }

        init {
            setBounds(0, 0, sizePx, sizePx)
        }

        override fun getIntrinsicWidth(): Int = sizePx

        override fun getIntrinsicHeight(): Int = sizePx

        override fun draw(canvas: Canvas) {
            val s = sizePx.toFloat()
            val p = s * 0.24f
            canvas.drawLine(p, p, s - p, s - p, stroke)
            canvas.drawLine(s - p, p, p, s - p, stroke)
        }

        override fun setAlpha(alpha: Int) {
            stroke.alpha = alpha
        }

        override fun setColorFilter(colorFilter: ColorFilter?) {
            stroke.colorFilter = colorFilter
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }

    fun moreDrawable(color: Int, sizePx: Int): Drawable = object : Drawable() {
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.color = color
            style = Paint.Style.FILL
        }

        init {
            setBounds(0, 0, sizePx, sizePx)
        }

        override fun getIntrinsicWidth(): Int = sizePx

        override fun getIntrinsicHeight(): Int = sizePx

        override fun draw(canvas: Canvas) {
            val s = sizePx.toFloat()
            val r = max(1.5f, s * 0.08f)
            val cy = s * 0.5f
            canvas.drawCircle(s * 0.25f, cy, r, fill)
            canvas.drawCircle(s * 0.5f, cy, r, fill)
            canvas.drawCircle(s * 0.75f, cy, r, fill)
        }

        override fun setAlpha(alpha: Int) {
            fill.alpha = alpha
        }

        override fun setColorFilter(colorFilter: ColorFilter?) {
            fill.colorFilter = colorFilter
        }

        @Deprecated("Deprecated in Java")
        override fun getOpacity(): Int = PixelFormat.TRANSLUCENT
    }
}
