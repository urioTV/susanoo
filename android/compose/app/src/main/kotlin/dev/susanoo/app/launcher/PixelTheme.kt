package dev.susanoo.app.launcher

import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.susanoo.app.R

/**
 * The pixel-art theme: the Rust UI's `theme.rs` translated to Compose.
 *
 * The design rules are the same ones, deliberately: no rounded corners, 2 dp
 * borders, solid offset shadows (never blurred), Terminus at its design sizes
 * (12 / 16 / 24 / 32), and no colour or size hardcoded in a screen.
 */

/** Terminus regular and bold. OFL-1.1; the licence ships in `res/raw/terminus_license.txt`. */
val Terminus: FontFamily = FontFamily(
    Font(R.font.terminus, weight = FontWeight.Normal),
    Font(R.font.terminus_bold, weight = FontWeight.Bold),
)

/** Small text size (Terminus design size). */
val SmallText = 12.sp

/** Body text size (Terminus design size). */
val BodyText = 16.sp

/** Section title size (Terminus design size). */
val TitleText = 24.sp

/** Hero size (Terminus design size). */
val HeroText = 32.sp

/** Border thickness. */
val BorderWidth = 2.dp

/** Hard shadow offset. */
val ShadowOffset = 3.dp

/** The smallest finger target the phone launcher draws. */
val Touch = 48.dp

/** Height of the main actions and of a header row. */
val LargeTouch = 56.dp

private fun text(size: androidx.compose.ui.unit.TextUnit, weight: FontWeight = FontWeight.Normal) =
    TextStyle(
        fontFamily = Terminus,
        fontSize = size,
        lineHeight = size * 1.25f,
        fontWeight = weight,
        color = Pixel.Text,
    )

private val LauncherTypography = Typography(
    displayLarge = text(HeroText, FontWeight.Bold),
    headlineLarge = text(HeroText, FontWeight.Bold),
    headlineMedium = text(TitleText, FontWeight.Bold),
    titleLarge = text(TitleText, FontWeight.Bold),
    titleMedium = text(BodyText, FontWeight.Bold),
    titleSmall = text(BodyText, FontWeight.Bold),
    bodyLarge = text(BodyText),
    bodyMedium = text(BodyText),
    bodySmall = text(SmallText),
    labelLarge = text(SmallText, FontWeight.Bold),
    labelMedium = text(SmallText),
    labelSmall = text(SmallText),
)

/**
 * The app's theme. Material components (the on-screen controls editor, the
 * system dialogs) inherit these colours and the Terminus family, so a screen
 * outside this package cannot fall back to a different visual language.
 */
@Composable
fun LauncherTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Pixel.Accent,
            onPrimary = Pixel.AccentText,
            primaryContainer = Pixel.Accent,
            onPrimaryContainer = Pixel.AccentText,
            secondary = Pixel.AccentHi,
            onSecondary = Pixel.AccentText,
            secondaryContainer = Pixel.PanelActive,
            onSecondaryContainer = Pixel.Text,
            tertiary = Pixel.Success,
            onTertiary = Pixel.AccentText,
            background = Pixel.Bg,
            onBackground = Pixel.Text,
            surface = Pixel.Panel,
            onSurface = Pixel.Text,
            surfaceVariant = Pixel.PanelHi,
            onSurfaceVariant = Pixel.TextDim,
            surfaceTint = Pixel.Accent,
            outline = Pixel.Border,
            outlineVariant = Pixel.BorderHi,
            error = Pixel.Danger,
            onError = Pixel.Text,
            errorContainer = Pixel.Panel,
            onErrorContainer = Pixel.Danger,
        ),
        typography = LauncherTypography,
        content = content,
    )
}

/**
 * A pixel panel: optional hard shadow, flat fill, 2 dp border drawn inside the
 * edge. Nothing here rounds a corner.
 */
fun Modifier.pixelPanel(
    fill: Color,
    border: Color,
    shadow: Boolean = false,
): Modifier = drawBehind {
    val stroke = BorderWidth.toPx()
    if (shadow) {
        val offset = ShadowOffset.toPx()
        drawRect(Pixel.Shadow, topLeft = Offset(offset, offset), size = size)
    }
    drawRect(fill)
    drawRect(
        color = border,
        topLeft = Offset(stroke / 2f, stroke / 2f),
        size = Size((size.width - stroke).coerceAtLeast(0f), (size.height - stroke).coerceAtLeast(0f)),
        style = Stroke(stroke),
    )
}

/** A 2 dp hard-edged overlay on the focused control, the pixel focus ring. */
fun Modifier.pixelFocusOutline(focused: Boolean): Modifier = if (!focused) {
    this
} else {
    drawWithContent {
        drawContent()
        val stroke = BorderWidth.toPx()
        drawRect(
            color = Pixel.AccentHi,
            topLeft = Offset(stroke / 2f, stroke / 2f),
            size = Size((size.width - stroke).coerceAtLeast(0f), (size.height - stroke).coerceAtLeast(0f)),
            style = Stroke(stroke),
        )
    }
}

/** A separator line, the pixel UI's one-pixel rule. */
@Composable
fun PixelSeparator(modifier: Modifier = Modifier, color: Color = Pixel.Border, height: Dp = BorderWidth) {
    Box(modifier.fillMaxWidth().height(height).background(color))
}

/** An uppercase section heading inside a screen or sheet. */
@Composable
fun SectionLabel(text: String, modifier: Modifier = Modifier) {
    androidx.compose.material3.Text(
        text = text.uppercase(),
        color = Pixel.TextFaint,
        style = MaterialTheme.typography.labelLarge,
        modifier = modifier.padding(top = 14.dp, bottom = 4.dp),
    )
}

/** The shared interaction state of one pixel control. */
@Composable
private fun pixelInteraction(): MutableInteractionSource = remember { MutableInteractionSource() }

/**
 * The surface of a pixel control: pressed, focused and disabled colours, the
 * focus ring and the click target. [content] is drawn inside the border.
 */
@Composable
fun PixelControl(
    tag: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    primary: Boolean = false,
    selected: Boolean? = null,
    contentDescription: String? = null,
    surface: Boolean = true,
    fill: Color? = null,
    border: Color? = null,
    shadow: Boolean = false,
    interactionSource: MutableInteractionSource? = null,
    content: @Composable BoxScope.() -> Unit,
) {
    val source = interactionSource ?: pixelInteraction()
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()

    val fillColour = fill ?: when {
        !enabled -> Pixel.Panel
        primary && pressed -> Pixel.AccentHi
        primary -> Pixel.Accent
        pressed -> Pixel.PanelActive
        focused -> Pixel.PanelHi
        else -> Pixel.Panel
    }
    val borderColour = border ?: when {
        !enabled -> Pixel.Border
        primary -> Pixel.AccentHi
        pressed -> Pixel.Accent
        focused -> Pixel.BorderHi
        else -> Pixel.Border
    }

    val semantics = Modifier.semantics {
        if (contentDescription != null) this.contentDescription = contentDescription
    }
    val interaction = if (selected != null) {
        semantics.selectable(
            selected = selected,
            enabled = enabled,
            role = Role.Button,
            interactionSource = source,
            indication = null,
            onClick = onClick,
        )
    } else {
        semantics.clickable(
            enabled = enabled,
            role = Role.Button,
            interactionSource = source,
            indication = null,
            onClick = onClick,
        )
    }

    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .defaultMinSize(minWidth = Touch, minHeight = Touch)
            .then(if (surface) Modifier.pixelPanel(fillColour, borderColour, shadow = enabled && shadow && !pressed) else Modifier)
            .pixelFocusOutline(focused)
            .then(interaction)
            .testTag(tag),
        content = content,
    )
}

/** A flat pixel button with a text label; primary buttons use the accent. */
@Composable
fun PixelButton(
    label: String,
    tag: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    primary: Boolean = false,
    height: Dp = Touch,
    minWidth: Dp = Touch,
    contentDescription: String? = null,
    shadow: Boolean = false,
) {
    PixelControl(
        tag = tag,
        onClick = onClick,
        enabled = enabled,
        primary = primary,
        shadow = shadow,
        modifier = modifier.defaultMinSize(minWidth = minWidth, minHeight = height),
        contentDescription = contentDescription,
    ) {
        androidx.compose.material3.Text(
            text = label,
            style = MaterialTheme.typography.labelLarge,
            color = when {
                !enabled -> Pixel.TextFaint
                primary -> Pixel.AccentText
                else -> Pixel.Text
            },
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
        )
    }
}

/** A chip: a button that shows whether its value is the one in force. */
@Composable
fun PixelChip(
    label: String,
    tag: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = Touch,
) {
    PixelControl(
        tag = tag,
        onClick = onClick,
        enabled = enabled,
        primary = selected,
        selected = selected,
        modifier = modifier.defaultMinSize(minWidth = Touch, minHeight = height),
    ) {
        androidx.compose.material3.Text(
            text = label,
            style = MaterialTheme.typography.bodyMedium,
            color = when {
                !enabled -> Pixel.TextFaint
                selected -> Pixel.AccentText
                else -> Pixel.Text
            },
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
        )
    }
}

/** A square pixel button that draws an icon instead of a label. */
@Composable
fun PixelIconButton(
    tag: String,
    contentDescription: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    primary: Boolean = false,
    selected: Boolean? = null,
    surface: Boolean = true,
    fill: Color? = null,
    border: Color? = null,
    shadow: Boolean = false,
    interactionSource: MutableInteractionSource? = null,
    content: @Composable BoxScope.() -> Unit,
) {
    PixelControl(
        tag = tag,
        onClick = onClick,
        enabled = enabled,
        primary = primary,
        selected = selected,
        contentDescription = contentDescription,
        surface = surface,
        fill = fill,
        border = border,
        shadow = shadow,
        interactionSource = interactionSource,
        modifier = modifier,
        content = content,
    )
}

/** The on/off tick of a setting row, drawn as the old 14 dp hard-edged box. */
@Composable
fun PixelTick(checked: Boolean, enabled: Boolean) {
    val fill = Pixel.Panel
    val border = if (enabled) Pixel.Border else Pixel.TextFaint
    Box(
        Modifier
            .size(14.dp)
            .pixelPanel(fill, border),
    ) {
        if (checked) {
            Canvas(Modifier.fillMaxSize()) {
                val ink = Pixel.Text
                val stroke = 1.5.dp.toPx()
                drawLine(
                    ink,
                    start = Offset(size.width * 0.22f, size.height * 0.52f),
                    end = Offset(size.width * 0.43f, size.height * 0.74f),
                    strokeWidth = stroke,
                )
                drawLine(
                    ink,
                    start = Offset(size.width * 0.43f, size.height * 0.74f),
                    end = Offset(size.width * 0.79f, size.height * 0.28f),
                    strokeWidth = stroke,
                )
            }
        }
    }
}

/** A setting row with an on/off tick; the whole row is one touch target. */
@Composable
fun PixelToggleRow(
    title: String,
    hint: String,
    checked: Boolean,
    enabled: Boolean,
    tag: String,
    onChange: (Boolean) -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .defaultMinSize(minHeight = 52.dp)
            .testTag(tag)
            .toggleable(value = checked, enabled = enabled, role = Role.Checkbox, onValueChange = onChange)
            .padding(vertical = 8.dp),
    ) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            androidx.compose.material3.Text(
                title,
                style = MaterialTheme.typography.bodyMedium,
                color = if (enabled) Pixel.Text else Pixel.TextFaint,
            )
            androidx.compose.material3.Text(
                hint,
                style = MaterialTheme.typography.bodySmall,
                color = Pixel.TextFaint,
            )
        }
        Box(Modifier.padding(end = 12.dp)) { PixelTick(checked, enabled) }
    }
}

/** A minus/number/plus row, for touch, keyboard and pad alike. */
@Composable
fun PixelStepperRow(
    title: String,
    value: String,
    enabled: Boolean,
    downTag: String,
    upTag: String,
    onStep: (Int) -> Unit,
) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().height(Touch),
    ) {
        androidx.compose.material3.Text(
            title,
            style = MaterialTheme.typography.bodyMedium,
            color = if (enabled) Pixel.Text else Pixel.TextFaint,
            modifier = Modifier.weight(1f).padding(end = 8.dp),
        )
        PixelButton("-", downTag, { onStep(-1) }, enabled = enabled, minWidth = Touch, height = Touch)
        androidx.compose.material3.Text(
            value,
            style = MaterialTheme.typography.titleMedium,
            color = if (enabled) Pixel.Text else Pixel.TextFaint,
            maxLines = 1,
            modifier = Modifier.width(56.dp).padding(horizontal = 4.dp),
        )
        PixelButton("+", upTag, { onStep(1) }, enabled = enabled, minWidth = Touch, height = Touch)
    }
}

/**
 * A single-line pixel text field: input background, 2 dp border, Terminus,
 * the placeholder shown while empty, and the keyboard's action wired through.
 */
@Composable
fun PixelTextField(
    value: String,
    onValueChange: (String) -> Unit,
    tag: String,
    placeholder: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    height: Dp = LargeTouch,
    imeAction: ImeAction = ImeAction.Search,
    onImeAction: () -> Unit = {},
    /** Claims the focus move out of the editor (Down into the shelf, say). */
    onLeave: ((FocusDirection?) -> Boolean)? = null,
) {
    var focused by remember { mutableStateOf(false) }
    val keyboard = LocalSoftwareKeyboardController.current
    val focus = LocalFocusManager.current

    fun leaveEditor(direction: FocusDirection?) {
        keyboard?.hide()
        if (onLeave?.invoke(direction) == true) return
        val directions = listOfNotNull(direction, FocusDirection.Down, FocusDirection.Up, FocusDirection.Right, FocusDirection.Left)
        if (!directions.distinct().any(focus::moveFocus)) focus.clearFocus(force = true)
    }

    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        enabled = enabled,
        singleLine = true,
        textStyle = TextStyle(
            fontFamily = Terminus,
            fontSize = BodyText,
            color = if (enabled) Pixel.Text else Pixel.TextDim,
        ),
        cursorBrush = SolidColor(Pixel.Accent),
        keyboardOptions = KeyboardOptions(imeAction = imeAction),
        keyboardActions = KeyboardActions(
            onSearch = {
                leaveEditor(FocusDirection.Down)
                onImeAction()
            },
            onDone = {
                leaveEditor(FocusDirection.Down)
                onImeAction()
            },
        ),
        modifier = modifier
            .height(height)
            .pixelPanel(Pixel.InputBg, if (focused) Pixel.BorderHi else Pixel.Border)
            .onFocusChanged { focused = it.isFocused }
            .onPreviewKeyEvent { event ->
                // BasicTextField owns keyboard arrows for cursor movement. A pad
                // instead navigates the screen, even after the player types.
                val native = event.nativeKeyEvent
                val exit = editorExit(native.keyCode, native.source, native.device?.sources)
                if (exit == null) {
                    false
                } else {
                    if (event.type == KeyEventType.KeyDown) {
                        val direction = when (exit) {
                            EditorExit.LEFT -> FocusDirection.Left
                            EditorExit.RIGHT -> FocusDirection.Right
                            EditorExit.UP -> FocusDirection.Up
                            EditorExit.DOWN -> FocusDirection.Down
                            EditorExit.BACK -> null
                        }
                        leaveEditor(direction)
                    }
                    true
                }
            }
            .padding(horizontal = 14.dp)
            .testTag(tag),
        decorationBox = { inner ->
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.CenterStart) {
                if (value.isEmpty()) {
                    androidx.compose.material3.Text(
                        placeholder,
                        style = MaterialTheme.typography.bodyMedium,
                        color = Pixel.TextFaint,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                inner()
            }
        },
    )
}

/** A small rotating block, the pixel UI's "work in progress" mark. */
@Composable
fun PixelSpinner(modifier: Modifier = Modifier, dimension: Dp = 24.dp) {
    val transition = rememberInfiniteTransition(label = "pixel-spinner")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(tween(durationMillis = 900, easing = LinearEasing), RepeatMode.Restart),
        label = "pixel-spinner-angle",
    )
    Canvas(modifier.size(dimension)) {
        val cell = dimension.toPx() / 6f
        val radius = dimension.toPx() / 2f - cell
        rotate(angle) {
            repeat(4) { index ->
                val step = index * (360f / 4f)
                val radians = Math.toRadians(step.toDouble())
                val centre = Offset(
                    x = size.width / 2f + (radius * kotlin.math.cos(radians)).toFloat(),
                    y = size.height / 2f + (radius * kotlin.math.sin(radians)).toFloat(),
                )
                drawRect(
                    color = Pixel.Accent.copy(alpha = if (index == 0) 1f else 0.45f),
                    topLeft = Offset(centre.x - cell / 2f, centre.y - cell / 2f),
                    size = Size(cell, cell),
                )
            }
        }
    }
}

/** An error the player must read: the message, and what happened to the data. */
@Composable
fun ErrorPanel(
    title: String,
    message: String,
    tag: String,
    modifier: Modifier = Modifier,
    footnote: String? = "Nothing was changed: the file is left as it is, so it can be repaired or reported.",
    actions: @Composable () -> Unit = {},
) {
    Column(
        modifier
            .fillMaxWidth()
            .pixelPanel(Pixel.Panel, Pixel.Danger)
            .padding(14.dp)
            .testTag(tag),
    ) {
        androidx.compose.material3.Text(
            title.uppercase(),
            style = MaterialTheme.typography.titleMedium,
            color = Pixel.Danger,
        )
        androidx.compose.material3.Text(
            message,
            style = MaterialTheme.typography.bodySmall,
            color = Pixel.TextDim,
            modifier = Modifier.padding(top = 6.dp),
        )
        if (footnote != null) {
            androidx.compose.material3.Text(
                footnote,
                style = MaterialTheme.typography.bodySmall,
                color = Pixel.TextFaint,
                modifier = Modifier.padding(top = 6.dp),
            )
        }
        Box(Modifier.padding(top = 10.dp)) { actions() }
    }
}
