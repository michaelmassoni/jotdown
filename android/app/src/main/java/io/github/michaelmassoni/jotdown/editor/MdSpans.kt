package io.github.michaelmassoni.jotdown.editor

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Typeface
import android.text.Layout
import android.text.TextPaint
import android.text.style.CharacterStyle
import android.text.style.LeadingMarginSpan
import android.text.style.LineBackgroundSpan
import android.text.style.MetricAffectingSpan
import android.text.style.UpdateAppearance

/** Colours for live preview, taken from the Material theme. */
data class Palette(
    val text: Int,
    val muted: Int,
    val accent: Int,
    val codeBg: Int,
    val quoteBar: Int,
    val tagBg: Int,
    val density: Float,
    /** Drawn on the accent colour (the tick in a done checkbox). */
    val onAccent: Int = 0xFFFFFFFF.toInt(),
)

/** Every span Live preview adds, so a restyle removes exactly its own. */
interface MdSpan

// ---- styling (always present) ----

class HeadingSpan(val level: Int) : MetricAffectingSpan(), MdSpan {
    // Same scale as the Linux editor (linux/src/editor.rs, `Tags::new`).
    private val scale = floatArrayOf(1.75f, 1.45f, 1.25f, 1.1f, 1f, 1f)[(level - 1).coerceIn(0, 5)]
    private fun apply(p: TextPaint) {
        p.textSize *= scale
        p.isFakeBoldText = false
        p.typeface = Typeface.create(p.typeface, Typeface.BOLD)
    }
    override fun updateDrawState(tp: TextPaint) = apply(tp)
    override fun updateMeasureState(tp: TextPaint) = apply(tp)
}

class StrongSpan : MetricAffectingSpan(), MdSpan {
    override fun updateDrawState(tp: TextPaint) = bold(tp)
    override fun updateMeasureState(tp: TextPaint) = bold(tp)
    private fun bold(p: TextPaint) {
        val style = (p.typeface?.style ?: 0) or Typeface.BOLD
        p.typeface = Typeface.create(p.typeface, style)
    }
}

class EmphasisSpan : MetricAffectingSpan(), MdSpan {
    override fun updateDrawState(tp: TextPaint) = italic(tp)
    override fun updateMeasureState(tp: TextPaint) = italic(tp)
    private fun italic(p: TextPaint) {
        val style = (p.typeface?.style ?: 0) or Typeface.ITALIC
        p.typeface = Typeface.create(p.typeface, style)
    }
}

class StrikeSpan : CharacterStyle(), UpdateAppearance, MdSpan {
    override fun updateDrawState(tp: TextPaint) { tp.isStrikeThruText = true }
}

/** Inline `code`: monospace, slightly smaller, tinted background. */
class CodeSpan(private val bg: Int) : MetricAffectingSpan(), MdSpan {
    override fun updateDrawState(tp: TextPaint) {
        mono(tp)
        tp.bgColor = bg
    }
    override fun updateMeasureState(tp: TextPaint) = mono(tp)
}

/** Fenced code block: monospace with a full-width background. */
class CodeBlockSpan(private val bg: Int) : MetricAffectingSpan(), LineBackgroundSpan, MdSpan {
    override fun updateDrawState(tp: TextPaint) = mono(tp)
    override fun updateMeasureState(tp: TextPaint) = mono(tp)
    override fun drawBackground(
        canvas: Canvas, paint: Paint, left: Int, right: Int, top: Int, baseline: Int, bottom: Int,
        text: CharSequence, start: Int, end: Int, lineNumber: Int,
    ) {
        val c = paint.color
        paint.color = bg
        canvas.drawRect(left.toFloat(), top.toFloat(), right.toFloat(), bottom.toFloat(), paint)
        paint.color = c
    }
}

private fun mono(p: TextPaint) {
    p.typeface = Typeface.MONOSPACE
    p.textSize *= 0.92f
}

class LinkSpan(private val color: Int) : CharacterStyle(), UpdateAppearance, MdSpan {
    override fun updateDrawState(tp: TextPaint) {
        tp.color = color
        tp.isUnderlineText = true
    }
}

/** Muted text: syntax on the cursor line, list numbers, image markup, frontmatter. */
class MutedSpan(private val color: Int) : CharacterStyle(), UpdateAppearance, MdSpan {
    override fun updateDrawState(tp: TextPaint) { tp.color = color }
}

class AccentSpan(private val color: Int, private val bg: Int = 0) : CharacterStyle(), UpdateAppearance, MdSpan {
    val hasBg get() = bg != 0
    override fun updateDrawState(tp: TextPaint) {
        tp.color = color
        if (bg != 0) tp.bgColor = bg
    }
}

/** Block quote: a bar in the margin, italic, muted. */
class QuoteSpan(private val bar: Int, private val color: Int, private val density: Float) :
    MetricAffectingSpan(), LeadingMarginSpan, MdSpan {
    override fun getLeadingMargin(first: Boolean) = (14 * density).toInt()
    override fun drawLeadingMargin(
        c: Canvas, p: Paint, x: Int, dir: Int, top: Int, baseline: Int, bottom: Int,
        text: CharSequence, start: Int, end: Int, first: Boolean, layout: Layout?,
    ) {
        val old = p.color
        val style = p.style
        p.color = bar
        p.style = Paint.Style.FILL
        val w = 3 * density
        c.drawRect(x + dir * 2 * density, top.toFloat(), x + dir * (2 * density + w), bottom.toFloat(), p)
        p.color = old
        p.style = style
    }
    override fun updateDrawState(tp: TextPaint) {
        tp.color = color
        tp.typeface = Typeface.create(tp.typeface, Typeface.ITALIC)
    }
    override fun updateMeasureState(tp: TextPaint) {
        tp.typeface = Typeface.create(tp.typeface, Typeface.ITALIC)
    }
}

/** Marks a whole block for region growth (frontmatter, tables); style comes from other spans. */
class BlockMark(val kind: Kind) : MdSpan {
    enum class Kind { Frontmatter, Table }
}

class TableSpan : MetricAffectingSpan(), MdSpan {
    override fun updateDrawState(tp: TextPaint) { tp.typeface = Typeface.MONOSPACE }
    override fun updateMeasureState(tp: TextPaint) { tp.typeface = Typeface.MONOSPACE }
}

// ---- markers: where drawn/hidden replacements go off the cursor line ----

/** Hideable markdown punctuation (`#`, `**`, link URLs, …). Muted when shown. */
class SyntaxMark(color: Int) : CharacterStyle(), UpdateAppearance, MdSpan {
    private val c = color
    override fun updateDrawState(tp: TextPaint) { tp.color = c }
}

class TaskMark(val done: Boolean) : MdSpan
class BulletMark : MdSpan
class RuleMark : MdSpan

// ---- drawn elements (only off the cursor line) ----
//
// Not ReplacementSpans: DynamicLayout marks every block holding one as
// "always redraw", so every frame re-recorded the whole note (seconds per
// keystroke on a 40 KB note). As on Linux, the markdown is shrunk or made
// transparent instead, and NoteEditText.onDraw paints checkboxes, bullets
// and rules over the visible lines.

/** A span that exists only while its line isn't the cursor line ([MarkerDrawn]: while the cursor isn't on it). */
interface Drawn : MdSpan

/** Hides syntax by shrinking it to almost nothing (hit-testing stays exact). */
open class HiddenSpan : MetricAffectingSpan(), Drawn {
    override fun updateMeasureState(tp: TextPaint) { tp.textSize *= 0.01f }
    override fun updateDrawState(tp: TextPaint) {
        tp.textSize *= 0.01f
        tp.color = 0
    }
}

/**
 * A list marker's drawn part (checkbox, bullet, a task's hidden "- "). It
 * shows as markdown only while the cursor is on the marker, not anywhere on
 * its line (as in Obsidian).
 */
interface MarkerDrawn : Drawn

/** A task's "- " before its checkbox, hidden with it. */
class MarkerHiddenSpan : HiddenSpan(), MarkerDrawn

/** Inline syntax (`**`, a backtick, `[ ](url)`...), shown only while the cursor is in or next to its element. */
class InlineHiddenSpan : HiddenSpan(), MarkerDrawn

/** An inline element whose syntax shows only while the cursor is in it (as in Obsidian). */
fun isInlineElement(o: Any) = o is StrongSpan || o is EmphasisSpan || o is StrikeSpan || o is CodeSpan || o is LinkSpan

/**
 * Transparent text stretched sideways to [ems] of room; NoteEditText draws
 * the element there. [length] is how many characters the span covers.
 */
abstract class Reserve(private val ems: Float, private val sample: String) : MetricAffectingSpan(), Drawn {
    private fun reserve(tp: TextPaint) {
        val w = tp.measureText(sample)
        if (w > 0) tp.textScaleX *= ems * tp.textSize / w
    }
    override fun updateMeasureState(tp: TextPaint) = reserve(tp)
    override fun updateDrawState(tp: TextPaint) {
        reserve(tp)
        tp.color = 0
    }
}

/** `[ ]` / `[x]` drawn as a checkbox; tapping it toggles (see [NoteEditText]). */
class CheckboxSpan(val done: Boolean) : Reserve(CHECKBOX_EMS, if (done) "[x]" else "[ ]"), MarkerDrawn {
    companion object { const val CHECKBOX_EMS = 1.35f }
}

/** `-`/`*`/`+` list marker drawn as a bullet dot. */
class BulletSpan : Reserve(0.9f, "-"), MarkerDrawn

/** `---` thematic break, drawn as a line across the text width. */
class RuleSpan : Reserve(1f, "---")

/** Marks an image that is alone on its line (drawn off the cursor line). */
class ImageMark : MdSpan

/**
 * Makes an image line tall enough for its picture; NoteEditText.onDraw paints
 * [bitmap] there. A line-height span, not a ReplacementSpan (see above).
 */
class ImageLineSpan(val bitmap: android.graphics.Bitmap, private val pad: Int) :
    android.text.style.LineHeightSpan, Drawn {
    override fun chooseHeight(text: CharSequence?, start: Int, end: Int, spanstartv: Int, lineHeight: Int, fm: android.graphics.Paint.FontMetricsInt) {
        val need = bitmap.height + 2 * pad - (fm.descent - fm.ascent)
        if (need > 0) {
            fm.descent += need
            fm.bottom = maxOf(fm.bottom, fm.descent)
        }
    }

    /** Where the picture goes in the line: below this much top padding. */
    val top get() = pad
}
