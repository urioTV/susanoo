package dev.susanoo.app.launcher

import android.view.KeyEvent
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.blur
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import dev.susanoo.app.data.GameEntry
import kotlin.math.roundToInt

/** A focus request is only valid once its target is composed; after a reload it may not be. */
private fun FocusRequester.tryRequest() {
    runCatching { requestFocus() }
}

/** How big a case is relative to the focused one, at [distance] cases away. */
private fun scaleAt(distance: Float): Float =
    if (distance >= 0f) 1f / (1f + 0.60f * distance) else 1f / (1f + 0.20f * -distance)

/** The cinematic wash behind the shelf: the focused game's own cover, blurred. */
@Composable
fun HeroBackdrop(game: GameEntry?, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxSize().background(Pixel.Bg)) {
        AnimatedContent(
            targetState = game,
            transitionSpec = { fadeIn(tween(360)) togetherWith fadeOut(tween(300)) },
            label = "hero",
        ) { shown ->
            val picture = shown?.let { rememberCoverImage(it.path, it.id) }
            Box(Modifier.fillMaxSize()) {
                if (picture != null) {
                    Image(
                        bitmap = picture,
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        modifier = Modifier.fillMaxSize().blur(26.dp).graphicsLayer { alpha = 0.62f },
                    )
                }
                // The picture is a mood, never the subject: keep the games readable.
                Box(
                    Modifier.fillMaxSize().background(
                        Brush.verticalGradient(
                            0f to Pixel.Bg.copy(alpha = 0.55f),
                            0.42f to Pixel.Bg.copy(alpha = 0.30f),
                            0.78f to Pixel.Bg.copy(alpha = 0.72f),
                            1f to Pixel.Bg,
                        ),
                    ),
                )
                Box(
                    Modifier.fillMaxSize().background(
                        Brush.horizontalGradient(
                            0f to Pixel.Bg.copy(alpha = 0.72f),
                            0.55f to Color.Transparent,
                            1f to Pixel.Bg.copy(alpha = 0.55f),
                        ),
                    ),
                )
            }
        }
    }
}

/**
 * The shelf as a console home screen draws it: the focused case is large on the
 * left, its neighbours step down to the right, and the whole row slides with a
 * single spring when the selection moves.
 */
@Composable
fun GameShelf(
    games: List<GameEntry>,
    onPlay: (String) -> Unit,
    onFavorite: (String) -> Unit,
    onContext: (GameEntry, () -> Unit) -> Unit,
    onTabs: () -> Boolean,
    onFocusGame: (GameEntry) -> Unit,
    registerEntry: ((() -> Unit) -> Unit)? = null,
) {
    if (games.isEmpty()) return
    var focused by remember(games.first().id) { mutableIntStateOf(0) }
    val requested = remember(games.size, games.first().id) { List(games.size) { FocusRequester() } }
    val slide by animateFloatAsState(
        targetValue = focused.toFloat(),
        animationSpec = spring(dampingRatio = 0.86f, stiffness = Spring.StiffnessMediumLow),
        label = "shelf",
    )
    LaunchedEffect(games.size) { focused = focused.coerceIn(0, games.lastIndex) }
    // Focus moves only when the player asks for it: a reload of the library (a new
    // search, a scan) must never pull the focus out of the search field.
    val enter: () -> Unit = { requested.getOrNull(focused)?.tryRequest() }
    if (registerEntry != null) SideEffect { registerEntry(enter) }
    LaunchedEffect(focused, games.size) {
        games.getOrNull(focused)?.let(onFocusGame)
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val case = LauncherLayout.caseSize(maxWidth.value, maxHeight.value)
        val caseWidth = case.width.dp
        val caseHeight = case.height.dp
        val gap = 14f
        val lead = 28f

        Column(
            Modifier.align(Alignment.Center).fillMaxWidth(),
            horizontalAlignment = Alignment.Start,
        ) {
            AnimatedContent(
                targetState = games.getOrNull(focused),
                transitionSpec = { fadeIn(tween(220)) togetherWith fadeOut(tween(120)) },
                label = "hero-title",
            ) { game ->
                if (game != null) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier.fillMaxWidth().padding(start = 28.dp, end = 28.dp, bottom = 10.dp),
                    ) {
                        if (game.favorite) {
                            StarIcon(dimension = 18.dp, colour = Pixel.Accent)
                            Spacer(Modifier.width(10.dp))
                        }
                        Text(
                            text = game.displayTitle(),
                            style = MaterialTheme.typography.headlineSmall,
                            fontWeight = FontWeight.Bold,
                            color = Pixel.Text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        Spacer(Modifier.width(14.dp))
                        Text(
                            text = game.metaLine(),
                            style = MaterialTheme.typography.bodySmall,
                            color = Pixel.TextFaint,
                            maxLines = 1,
                        )
                    }
                }
            }
            Box(Modifier.fillMaxWidth().height(caseHeight)) {
                val lefts = FloatArray(games.size)
                var cursor = lead
                for (index in games.indices) {
                    lefts[index] = cursor
                    cursor += caseWidth.value * scaleAt(index - slide) + gap
                }
                // The focused case owns the lead edge; the ones before it slide out
                // of the row exactly as far as the focus has travelled.
                val shift = lefts.getOrElse(focused) { lead } - lead
                games.forEachIndexed { index, game ->
                    val distance = index - slide
                    if (distance > 5f || distance < -0.02f) return@forEachIndexed
                    val scale = scaleAt(distance)
                    CaseSlot(
                        game = game,
                        isFocused = index == focused,
                        width = caseWidth,
                        height = caseHeight,
                        scale = scale,
                        left = lefts[index] - shift,
                        rowHeight = caseHeight,
                        entry = requested[index],
                        onLeft = {
                            if (focused > 0) {
                                focused -= 1
                                requested[focused].tryRequest()
                            }
                        },
                        onRight = {
                            if (focused < games.lastIndex) {
                                focused += 1
                                requested[focused].tryRequest()
                            }
                        },
                        onFocus = { if (focused != index) focused = index },
                        onTabs = onTabs,
                        onPlay = { onPlay(game.id) },
                        onFavorite = { onFavorite(game.id) },
                        onContext = { restore -> onContext(game, restore) },
                    )
                }
            }
        }
        ShelfHints(Modifier.align(Alignment.BottomStart))
    }
}

/** One case placed on the row; it is laid out full size and scaled about its centre. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun CaseSlot(
    game: GameEntry,
    isFocused: Boolean,
    width: Dp,
    height: Dp,
    scale: Float,
    left: Float,
    rowHeight: Dp,
    entry: FocusRequester,
    onLeft: () -> Unit,
    onRight: () -> Unit,
    onFocus: () -> Unit,
    onTabs: () -> Boolean,
    onPlay: () -> Unit,
    onFavorite: () -> Unit,
    onContext: (restoreFocus: () -> Unit) -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val top = ((rowHeight - height) / 2).coerceAtLeast(0.dp)
    // Laid out at full size and drawn smaller: every glyph, badge and border
    // shrinks with the case instead of overflowing a squeezed box.
    val inset = (width * (1f - scale) / 2f)
    val insetY = (height * (1f - scale) / 2f)
    Box(
        Modifier
            .offset { IntOffset((left.dp + inset).roundToPx(), (top + insetY).roundToPx()) }
            .size(width, height)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .focusRequester(entry)
            .onFocusChanged { if (it.isFocused) onFocus() }
            .onPreviewKeyEvent { event ->
                val key = event.nativeKeyEvent
                when (key.keyCode) {
                    // Y (and a keyboard's menu key) opens the game's own actions, the
                    // one place favourites, removal and manual order live.
                    KeyEvent.KEYCODE_BUTTON_Y, KeyEvent.KEYCODE_MENU -> {
                        if (key.action == KeyEvent.ACTION_UP && !key.isCanceled) {
                            onContext { entry.tryRequest() }
                        }
                        true
                    }
                    KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_UP ->
                        if (key.action != KeyEvent.ACTION_DOWN) {
                            true
                        } else {
                            when (key.keyCode) {
                                KeyEvent.KEYCODE_DPAD_RIGHT -> onRight()
                                KeyEvent.KEYCODE_DPAD_LEFT -> onLeft()
                                else -> onTabs()
                            }
                            true
                        }
                    else -> false
                }
            }
            .combinedClickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onLongClickLabel = "Game actions for ${game.displayTitle()}",
                onLongClick = { onContext { entry.tryRequest() } },
                onClick = {
                    if (!isFocused) onFocus()
                    onPlay()
                },
            )
            .testTag(LauncherTags.card(game.id)),
    ) {
        CaseFront(
            game = game,
            focused = focused || isFocused,
            pressed = pressed,
            onFavorite = onFavorite,
            onActions = { onContext { entry.tryRequest() } },
            onTabs = onTabs,
        )
    }
}

/** The packaging: cover, scrim, title, badges, border, and the hard offset shadow. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun CaseFront(
    game: GameEntry,
    focused: Boolean,
    pressed: Boolean,
    onFavorite: () -> Unit,
    onActions: () -> Unit,
    onTabs: () -> Boolean,
) {
    val edge = when {
        focused -> Pixel.AccentHi
        else -> Pixel.Border
    }
    Box(
        Modifier
            .fillMaxSize()
            .drawWithContent {
                val shadow = if (focused) 9.dp.toPx() else 4.dp.toPx()
                drawRect(
                    color = Pixel.Shadow.copy(alpha = if (focused) 0.9f else 0.5f),
                    topLeft = Offset(shadow, shadow),
                    size = Size(size.width, size.height),
                )
                drawRect(color = Pixel.Panel, size = size)
                drawContent()
                drawRect(
                    color = edge,
                    style = androidx.compose.ui.graphics.drawscope.Stroke(width = 2.dp.toPx()),
                    topLeft = Offset(1.dp.toPx(), 1.dp.toPx()),
                    size = Size(size.width - 2.dp.toPx(), size.height - 2.dp.toPx()),
                )
            },
    ) {
        Cover(game, Modifier.fillMaxSize(), initialScale = 0.4f, contentScale = ContentScale.Crop)
        Box(
            Modifier
                .fillMaxSize()
                .background(
                    Brush.verticalGradient(
                        0f to Color.Transparent,
                        0.40f to Color.Transparent,
                        0.68f to Color.Black.copy(alpha = 0.55f),
                        1f to Color.Black.copy(alpha = 0.92f),
                    ),
                ),
        )
        Box(
            Modifier
                .fillMaxWidth()
                .height(2.dp)
                .background(if (focused) Pixel.AccentHi else Color.White.copy(alpha = 0.10f)),
        )
        if (game.engine.short.isNotEmpty() && game.engine.short != "?") {
            CaseChip(game.engine.short.uppercase(), Modifier.align(Alignment.TopStart).padding(8.dp))
        }
        if (game.favorite || focused) {
            FavouriteStar(
                game = game,
                onFavorite = onFavorite,
                scrim = true,
                dimension = 34.dp,
                modifier = Modifier.align(Alignment.TopEnd).padding(6.dp).focusProperties { canFocus = false },
            )
        }
        val art = rememberCoverImage(game.path, game.id)
        if (art != null && !focused) {
        Column(
            Modifier
                .align(Alignment.BottomStart)
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 10.dp),
        ) {
            Text(
                text = game.displayTitle(),
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Bold,
                color = Pixel.Text,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            val meta = game.metaLine()
            if (meta.isNotEmpty()) {
                Text(
                    text = meta,
                    style = MaterialTheme.typography.bodySmall,
                    color = Pixel.TextDim,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 2.dp),
                )
            }
        }
        }
        if (focused) {
            Box(
                Modifier
                    .align(Alignment.BottomCenter)
                    .fillMaxWidth()
                    .height(3.dp)
                    .background(Pixel.AccentHi),
            )
        }
    }
}

@Composable
private fun CaseChip(label: String, modifier: Modifier = Modifier) {
    Box(
        modifier
            .background(Pixel.Shadow.copy(alpha = 0.75f))
            .padding(horizontal = 6.dp, vertical = 3.dp),
    ) {
        Text(label, style = MaterialTheme.typography.labelSmall, color = Pixel.Accent, maxLines = 1)
    }
}

/** The control prompts along the foot of the screen, as a console home does. */
@Composable
fun ShelfHints(modifier: Modifier = Modifier, actions: Boolean = true) {
    Row(
        modifier.fillMaxWidth().padding(horizontal = 28.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Hint(PadGlyph.PLAY, "Play")
        Spacer(Modifier.width(20.dp))
        if (actions) {
            Hint(PadGlyph.ACTIONS, "Actions")
            Spacer(Modifier.width(20.dp))
        }
        Hint(PadGlyph.UP, "Tabs")
    }
}

private enum class PadGlyph(val letter: String) {
    PLAY("A"),
    ACTIONS("Y"),
    UP("↑"),
}

@Composable
private fun Hint(glyph: PadGlyph, label: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(
            Modifier
                .size(20.dp)
                .background(Pixel.PanelHi)
                .padding(2.dp),
            contentAlignment = Alignment.Center,
        ) {
            Text(glyph.letter, style = MaterialTheme.typography.labelSmall, color = Pixel.Text)
        }
        Spacer(Modifier.width(7.dp))
        Text(label, style = MaterialTheme.typography.bodySmall, color = Pixel.TextDim)
    }
}
