package dev.susanoo.app.launcher

import android.view.KeyEvent
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.susanoo.app.data.GameEntry

/** The optional compact list view. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun GameListRow(
    game: GameEntry,
    manual: Boolean,
    canEarlier: Boolean,
    canLater: Boolean,
    onPlay: () -> Unit,
    onFavorite: () -> Unit,
    onEarlier: () -> Unit,
    onLater: () -> Unit,
    onContext: () -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val pressed by source.collectIsPressedAsState()
    val border = if (focused || pressed) Pixel.Accent else Pixel.Border

    Column(
        Modifier
            .fillMaxWidth()
            .pixelPanel(Pixel.Panel, border)
            .pixelFocusOutline(focused)
            .combinedClickable(
                interactionSource = source,
                indication = null,
                role = Role.Button,
                onLongClickLabel = "Game actions for ${game.displayTitle()}",
                onLongClick = onContext,
                onClick = onPlay,
            )
            .testTag(LauncherTags.card(game.id)),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxWidth().height(88.dp).padding(start = 10.dp, end = 10.dp),
        ) {
            Cover(game, Modifier.size(60.dp), initialScale = 0.32f)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f).padding(end = 8.dp)) {
                Titles(game, titleMinHeight = 0.dp)
            }
            if (!manual) {
                CoverPlay(
                    tag = LauncherTags.play(game.id),
                    title = game.displayTitle(),
                    onClick = onPlay,
                )
                Spacer(Modifier.width(8.dp))
            }
            FavouriteStar(game = game, onFavorite = onFavorite, scrim = false)
        }
        if (manual) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                modifier = Modifier.fillMaxWidth().padding(start = 10.dp, end = 10.dp, bottom = 8.dp),
            ) {
                PixelButton(
                    label = "EARLIER",
                    tag = LauncherTags.earlier(game.id),
                    onClick = onEarlier,
                    enabled = canEarlier,
                    height = Touch,
                    modifier = Modifier.weight(1f),
                )
                PixelButton(
                    label = "LATER",
                    tag = LauncherTags.later(game.id),
                    onClick = onLater,
                    enabled = canLater,
                    height = Touch,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

/** The title and the metadata; [titleMinHeight] keeps a grid row's cards aligned. */
@Composable
internal fun Titles(game: GameEntry, titleMinHeight: Dp) {
    Box(Modifier.heightIn(min = titleMinHeight)) {
        Text(
            text = game.displayTitle(),
            style = MaterialTheme.typography.titleMedium,
            color = Pixel.Text,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
    val meta = game.metaLine()
    if (meta.isNotEmpty()) {
        Text(
            text = meta,
            style = MaterialTheme.typography.bodySmall,
            color = Pixel.TextFaint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(top = 2.dp),
        )
    }
}

/** The star: a 48 dp target inside the card, always visible, with a scrim over a cover. */
@Composable
internal fun FavouriteStar(
    game: GameEntry,
    onFavorite: () -> Unit,
    scrim: Boolean,
    modifier: Modifier = Modifier,
    dimension: Dp = Touch,
) {
    PixelIconButton(
        tag = LauncherTags.favorite(game.id),
        contentDescription = if (game.favorite) "Remove from favorites" else "Add to favorites",
        selected = game.favorite,
        onClick = onFavorite,
        surface = false,
        modifier = modifier.size(dimension),
    ) {
        if (scrim) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier.size(dimension * 0.75f).background(StarScrim),
            ) {
                StarIcon(dimension = 18.dp, colour = if (game.favorite) Pixel.Accent else Pixel.TextDim)
            }
        } else {
            StarIcon(dimension = 18.dp, colour = if (game.favorite) Pixel.Accent else Pixel.TextDim)
        }
    }
}

/** The explicit PLAY badge over a cover: a play triangle and a label on a dark plate. */
@Composable
private fun CoverPlay(
    tag: String,
    title: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val fill = if (pressed) Pixel.Accent else ControlScrim
    val border = if (pressed) Pixel.AccentHi else Pixel.Accent
    val ink = if (pressed) Pixel.AccentText else Pixel.Accent

    PixelIconButton(
        tag = tag,
        contentDescription = "Play $title",
        onClick = onClick,
        fill = fill,
        border = border,
        shadow = false,
        interactionSource = source,
        modifier = modifier.size(width = 76.dp, height = Touch),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            PlayTriangle(dimension = 14.dp, colour = ink)
            Spacer(Modifier.width(5.dp))
            Text(
                "PLAY",
                style = MaterialTheme.typography.labelLarge,
                color = ink,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
            )
        }
    }
}

/** A square overlay button with a chevron: earlier (left) or later (right). */
@Composable
private fun MoveButton(
    tag: String,
    contentDescription: String,
    left: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    PixelIconButton(
        tag = tag,
        contentDescription = contentDescription,
        onClick = onClick,
        enabled = enabled,
        fill = if (enabled) Pixel.PanelHi else Pixel.Panel,
        border = Pixel.Border,
        shadow = false,
        modifier = Modifier.size(Touch),
    ) {
        Chevron(left = left, dimension = 12.dp, colour = if (enabled) Pixel.Text else Pixel.TextFaint)
    }
}

/**
 * The game's picture slot: its cover (see [rememberCoverImage]) cropped to the
 * slot, or, while it loads or when the game has none, the identity colour with
 * the title's initial, as the old launcher draws it without art.
 */
@Composable
internal fun Cover(game: GameEntry, modifier: Modifier, initialScale: Float, contentScale: ContentScale = ContentScale.Crop) {
    val picture = rememberCoverImage(game.path, game.id)
    val bright = identityColor(game.id)
    BoxWithConstraints(
        modifier = modifier.background(
            Brush.linearGradient(
                listOf(
                    identityColor(game.id).copy(alpha = 0.30f).compositeOver(identityColorDark(game.id)),
                    identityColorDark(game.id),
                    Pixel.Bg,
                ),
            ),
        ),
        contentAlignment = Alignment.Center,
    ) {
        if (picture != null) {
            Image(
                bitmap = picture,
                contentDescription = null,
                contentScale = contentScale,
                filterQuality = FilterQuality.None,
                modifier = Modifier.fillMaxSize(),
            )
        } else {
            // No art: a designed plate, not a hole. A soft glow of the game's own
            // colour, its initial as a watermark, and the title below carry it.
            Canvas(Modifier.fillMaxSize()) {
                drawCircle(
                    brush = Brush.radialGradient(
                        colors = listOf(bright.copy(alpha = 0.42f), Color.Transparent),
                        center = Offset(size.width * 0.78f, size.height * 0.18f),
                        radius = size.maxDimension * 0.85f,
                    ),
                    radius = size.maxDimension * 0.85f,
                    center = Offset(size.width * 0.78f, size.height * 0.18f),
                )
                drawRect(
                    brush = Brush.verticalGradient(
                        colors = listOf(Color.Transparent, Pixel.Shadow.copy(alpha = 0.45f)),
                    ),
                )
                // A printed frame: an art-less case reads as a title card, not a void.
                val inset = 10.dp.toPx()
                drawRect(
                    // Neutral, never the game's colour: only the focused case may
                    // wear the accent, or three cases read as selected at once.
                    color = Color.White.copy(alpha = 0.10f),
                    topLeft = Offset(inset, inset),
                    size = Size(size.width - inset * 2, size.height - inset * 2),
                    style = androidx.compose.ui.graphics.drawscope.Stroke(width = 1.dp.toPx()),
                )
            }
            // The title *is* the cover when there is no art: set centred like the
            // front of a box, with the engine's name under it.
            Column(
                Modifier.fillMaxSize().padding(horizontal = 10.dp),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = game.displayTitle(),
                    color = Pixel.Text,
                    fontFamily = Terminus,
                    fontWeight = FontWeight.Bold,
                    fontSize = (minOf(this@BoxWithConstraints.maxWidth.value, this@BoxWithConstraints.maxHeight.value) * 0.13f)
                        .coerceIn(11f, 30f).sp,
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
                if (game.engine.short.isNotEmpty() && game.engine.short != "?") {
                    Text(
                        text = game.engine.short.uppercase(),
                        color = Pixel.TextDim,
                        fontFamily = Terminus,
                        fontSize = 10.sp,
                        modifier = Modifier.padding(top = 10.dp),
                    )
                }
            }
        }
    }
}
