package dev.susanoo.app.engine

import android.graphics.BitmapFactory
import android.view.KeyEvent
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
import androidx.compose.foundation.gestures.detectTapGestures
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import dev.susanoo.app.companion.BagItem
import dev.susanoo.app.companion.Battle
import dev.susanoo.app.companion.BattleMove
import dev.susanoo.app.companion.Companion
import dev.susanoo.app.companion.PartyMon
import dev.susanoo.app.controls.OnScreenControls
import dev.susanoo.app.controls.Shortcut
import dev.susanoo.app.display.PanelControls
import dev.susanoo.app.display.PanelLayout
import dev.susanoo.app.display.PanelTags
import dev.susanoo.app.launcher.Pixel
import dev.susanoo.app.launcher.PixelButton
import dev.susanoo.app.launcher.PixelChip
import dev.susanoo.app.launcher.pixelPanel
import java.io.File

private val panelKeys = listOf("SHIFT" to KeyEvent.KEYCODE_SHIFT_LEFT, "Q" to KeyEvent.KEYCODE_Q, "W" to KeyEvent.KEYCODE_W)

/**
 * The panel's pages: the game's own controls first (the page a fresh panel
 * opens on), then what the game knows about itself, and the battle last — a
 * battle that waits for an answer takes the panel over by itself.
 */
private enum class PanelPage(val label: String) {
    GAME("GAME"),
    PARTY("PARTY"),
    BAG("BAG"),
    DEX("DEX"),
    INFO("INFO"),
    BATTLE("BATTLE"),
}

/**
 * The second screen for a running game: the controls, and the companion's pages.
 *
 * The companion data comes from the game itself (see `Companion`), so a game
 * that publishes nothing simply has the GAME page: no empty tabs, no guessing.
 * The pages are the panel's own; the pad, when it is here, keeps its own area.
 */
@Composable
fun GamePanelControls(
    controls: GameControls,
    revision: Int,
    placement: PanelControls,
    ui: EngineUiState,
    companion: Companion?,
    onTogglePause: () -> Unit,
    onKeyboard: () -> Unit,
    onBattle: (String, Int) -> Unit,
) {
    val pickerOpen = controls.pickerOpen
    val hasPicker = pickerOpen && placement.padOnSecondScreen
    val padHidden = controls.session.padHidden
    val battle = companion?.battle
    val pages =
        remember(companion?.isKnown) {
            if (companion?.isKnown == true) PanelPage.entries else listOf(PanelPage.GAME)
        }
    var page by rememberSaveable { mutableIntStateOf(0) }
    var current = pages.getOrElse(page.coerceIn(0, pages.lastIndex)) { PanelPage.GAME }
    // The game is waiting for an answer: that question is what the panel shows,
    // whatever page the player had open.
    if (battle != null) current = PanelPage.BATTLE

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val split = PanelLayout.split(maxWidth.value, maxHeight.value)
        val content: @Composable (Modifier) -> Unit = { modifier ->
            Column(modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                if (pages.size > 1) {
                    PanelTabs(pages, current, enabled = !pickerOpen) { index -> page = index }
                }
                when (current) {
                    PanelPage.BATTLE -> BattlePage(battle, !pickerOpen, onBattle)
                    PanelPage.GAME ->
                        PanelButtons(controls, revision, placement, ui, !pickerOpen, onTogglePause, onKeyboard)
                    PanelPage.PARTY -> PartyPage(companion)
                    PanelPage.BAG -> BagPage(companion)
                    PanelPage.DEX -> DexPage(companion)
                    PanelPage.INFO -> InfoPage(companion)
                }
            }
        }
        val pad: @Composable (Modifier) -> Unit = { modifier ->
            Box(modifier.background(Pixel.InputBg).testTag(GameControlsTags.PANEL_PAD)) {
                if (!padHidden) {
                    OnScreenControls(
                        session = controls.session,
                        onEvents = controls::onScreenEvents,
                        modifier = Modifier.fillMaxSize(),
                        padHidden = false,
                        inert = ui.paused || hasPicker,
                        dimWhileInert = !hasPicker,
                    )
                }
            }
        }
        val inset = Modifier.fillMaxSize().padding(14.dp)
        when {
            !placement.padOnSecondScreen -> content(inset)
            split.sideBySide -> Row(inset, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.width(split.controlsExtent.dp).fillMaxHeight()) { content(Modifier.fillMaxSize()) }
                pad(Modifier.weight(1f).fillMaxHeight())
            }
            else -> Column(inset, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Box(Modifier.fillMaxWidth().height(split.controlsExtent.dp)) { content(Modifier.fillMaxSize()) }
                pad(Modifier.fillMaxWidth().weight(1f))
            }
        }
        if (hasPicker) GameSpeedPicker(controls, revision)
    }
}

/** The page tabs: one row of chips, the page in force filled in. */
@Composable
private fun PanelTabs(
    pages: List<PanelPage>,
    current: PanelPage,
    enabled: Boolean,
    onSelect: (Int) -> Unit,
) {
    Row(
        Modifier.fillMaxWidth().testTag(GameControlsTags.PANEL_TABS),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        pages.forEachIndexed { index, page ->
            PixelChip(
                label = page.label,
                tag = GameControlsTags.panelTab(page.label),
                selected = page == current,
                onClick = { onSelect(index) },
                enabled = enabled,
                modifier = Modifier.weight(1f).height(44.dp),
            )
        }
    }
}

// ------------------------------------------------------------------ the pages

@Composable
private fun PanelButtons(
    controls: GameControls,
    revision: Int,
    placement: PanelControls,
    ui: EngineUiState,
    enabled: Boolean,
    onTogglePause: () -> Unit,
    onKeyboard: () -> Unit,
) {
    @Suppress("UNUSED_PARAMETER") revision
    val plays = enabled && !ui.paused
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            if (ui.paused) "PAUSED" else "SUSANOO",
            style = MaterialTheme.typography.titleLarge,
            color = if (ui.paused) Pixel.Accent else Pixel.Text,
        )
        PanelHint(if (ui.paused) "The game is waiting on the main screen." else "Touch controls for the game on the main screen.")
        PixelButton(
            if (ui.paused) "RESUME" else "PAUSE", PanelTags.PAUSE, onTogglePause,
            Modifier.fillMaxWidth(), enabled = enabled && !ui.shortcutsOpen, primary = ui.paused,
        )
        PanelGrid(controls.panelSpeeds, Modifier.testTag(GameControlsTags.PANEL_SPEEDS)) { multiplier, cell ->
            PixelChip(
                "${multiplier}x", GameControlsTags.panelSpeed(multiplier), controls.speed.toInt() == multiplier,
                { controls.panelSpeed(multiplier) }, cell.height(48.dp), enabled = enabled,
            )
        }
        PixelButton(
            "KEYBOARD", GameControlsTags.PANEL_KEYBOARD, onKeyboard, Modifier.fillMaxWidth(),
            enabled = plays, primary = ui.imeWanted,
        )
        PanelGrid(panelKeys) { (label, code), cell ->
            PixelButton(label, PanelTags.key(code), { controls.panelTapKey(code) }, cell, enabled = plays)
        }
        val shortcuts = controls.session.profile.touchRows()
        if (shortcuts.isNotEmpty()) {
            PanelHint("EXTRA KEYS")
            PanelGrid(shortcuts, Modifier.testTag(PanelTags.EXTRA_KEYS), minWidth = 72f) { shortcut, cell ->
                PanelShortcut(shortcut, controls, plays, cell)
            }
        }
        if (placement.padSwitchVisible) {
            if (controls.session.padHidden) {
                PixelButton("SHOW PAD", PanelTags.SHOW_PAD, {
                    controls.session.showPad()
                    controls.onChanged()
                }, Modifier.fillMaxWidth(), enabled = enabled)
            } else {
                val here = placement.padOnSecondScreen
                PixelButton(
                    if (here) "PAD: THIS SCREEN" else "PAD: MAIN SCREEN", PanelTags.PAD_SWITCH,
                    placement.onTogglePad, Modifier.fillMaxWidth(), enabled = enabled, primary = here,
                )
            }
        }
    }
}

/**
 * The turn, played from the panel.
 *
 * The game is waiting on its own command menu or fight window; every button here
 * answers exactly what that window would have answered, so PP, targeting and
 * mega evolution stay the game's business. `BACK` returns to the command menu,
 * and touching the top screen at any moment gives the decision back to the game.
 */
@Composable
private fun BattlePage(battle: Battle?, enabled: Boolean, onBattle: (String, Int) -> Unit) {
    if (battle == null) {
        PanelEmpty("No battle.")
        return
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            battle.battler?.uppercase() ?: "BATTLE",
            style = MaterialTheme.typography.titleMedium,
            color = Pixel.Text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (battle.isCommand) {
            PanelHint("The game is waiting for your command.")
            battle.commands.forEachIndexed { index, label ->
                PixelButton(
                    label = label,
                    tag = GameControlsTags.panelBattleCommand(index),
                    onClick = { onBattle("command", index) },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = enabled,
                    primary = index == 0,
                    height = 52.dp,
                )
            }
        } else if (battle.isMove) {
            if (battle.moves.isEmpty()) {
                PanelHint("No moves: the game will use Struggle.")
            }
            battle.moves.forEachIndexed { index, move ->
                MoveButton(move, index, enabled) { onBattle("move", index) }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PixelButton(
                    label = "BACK",
                    tag = GameControlsTags.PANEL_BATTLE_BACK,
                    onClick = { onBattle("move", -1) },
                    modifier = Modifier.weight(1f),
                    enabled = enabled,
                    height = 48.dp,
                )
                if (battle.mega) {
                    PixelButton(
                        label = "MEGA",
                        tag = GameControlsTags.PANEL_BATTLE_MEGA,
                        onClick = { onBattle("move", -2) },
                        modifier = Modifier.weight(1f),
                        enabled = enabled,
                        height = 48.dp,
                    )
                }
            }
        }
    }
}

/** One move: its name, its type and the PP it has left. */
@Composable
private fun MoveButton(move: BattleMove, index: Int, enabled: Boolean, onClick: () -> Unit) {
    Row(
        Modifier
            .fillMaxWidth()
            .height(52.dp)
            .pixelPanel(
                if (move.usable) Pixel.Panel else Pixel.InputBg,
                if (move.usable) Pixel.Border else Pixel.BorderHi,
            )
            .testTag(GameControlsTags.panelBattleMove(index))
            .then(
                if (enabled && move.usable) {
                    Modifier.clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null,
                        onClick = onClick,
                    )
                } else {
                    Modifier
                },
            )
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            move.name?.takeIf { it.isNotBlank() } ?: "---",
            style = MaterialTheme.typography.bodyLarge,
            color = if (move.usable) Pixel.Text else Pixel.TextFaint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        move.type?.takeIf { it.isNotBlank() }?.let { type ->
            Text(type.uppercase(), style = MaterialTheme.typography.labelSmall, color = Pixel.TextDim)
            Spacer(Modifier.width(10.dp))
        }
        Text(
            "PP ${move.pp ?: "--"}/${move.ppMax ?: "--"}",
            style = MaterialTheme.typography.labelLarge,
            color = when {
                !move.usable -> Pixel.Danger
                (move.pp ?: 0) <= 0 -> Pixel.Danger
                else -> Pixel.TextDim
            },
            maxLines = 1,
        )
    }
}

/** The party: name, level, health and the status that says why it cannot fight. */
@Composable
private fun PartyPage(companion: Companion?) {
    val party = companion?.party.orEmpty()
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (party.isEmpty()) {
            PanelEmpty("The game has not published a party yet.")
            return@Column
        }
        party.forEachIndexed { index, mon -> PartyRow(index, mon, companion?.iconDir) }
    }
}

@Composable
private fun PartyRow(index: Int, mon: PartyMon, iconDir: String?) {
    Row(
        Modifier
            .fillMaxWidth()
            .pixelPanel(Pixel.Panel, Pixel.Border)
            .padding(horizontal = 10.dp, vertical = 8.dp)
            .testTag(GameControlsTags.panelParty(index)),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        PartyIcon(mon, iconDir)
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    mon.name?.takeIf { it.isNotBlank() } ?: "---",
                    style = MaterialTheme.typography.titleSmall,
                    color = if (mon.isFainted) Pixel.TextFaint else Pixel.Text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (mon.egg) {
                    Spacer(Modifier.width(8.dp))
                    Text("EGG", style = MaterialTheme.typography.labelSmall, color = Pixel.TextFaint)
                }
                mon.item?.takeIf { it.isNotBlank() }?.let { held ->
                    Spacer(Modifier.width(8.dp))
                    Text(held, style = MaterialTheme.typography.labelSmall, color = Pixel.Accent, maxLines = 1)
                }
            }
            HealthBar(mon, Modifier.fillMaxWidth().padding(top = 5.dp))
        }
        Spacer(Modifier.width(10.dp))
        Column(horizontalAlignment = Alignment.End) {
            Text(
                "Lv ${mon.level ?: "--"}",
                style = MaterialTheme.typography.labelLarge,
                color = Pixel.TextDim,
                maxLines = 1,
            )
            Text(
                "${mon.hp ?: "--"}/${mon.total ?: "--"}",
                style = MaterialTheme.typography.labelSmall,
                color = Pixel.TextFaint,
                maxLines = 1,
            )
        }
        mon.status?.takeIf { it.isNotBlank() && it != "nil" }?.let { status ->
            Spacer(Modifier.width(8.dp))
            Box(Modifier.background(Pixel.Danger).padding(horizontal = 5.dp, vertical = 2.dp)) {
                Text(status.uppercase(), style = MaterialTheme.typography.labelSmall, color = Pixel.Text, maxLines = 1)
            }
        }
    }
}

/**
 * The party icon, as the game drew it: its own sheet, its own frames.
 *
 * The file is the game's picture of this Pokémon (a fusion's included), written
 * by the companion script into Susanoo's data directory. A missing file is not
 * an error: the row simply keeps its text, which is what a game without icons
 * gets anyway.
 */
@Composable
private fun PartyIcon(mon: PartyMon, iconDir: String?) {
    val name = mon.icon
    val dir = iconDir
    val frames = (mon.iconFrames ?: 1).coerceAtLeast(1)
    val frame = (mon.iconFrame ?: 0).coerceAtLeast(1)
    val sheet =
        remember(name, dir) {
            if (name == null || dir == null) {
                null
            } else {
                runCatching { BitmapFactory.decodeFile(File(dir, name).absolutePath) }.getOrNull()
            }
        }
    // Essentials animates a party icon by stepping through its frames.
    val step by rememberInfiniteTransition(label = "party-icon").animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 400 * frames, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "party-icon-step",
    )
    val which = if (frames > 1) (step * frames).toInt().coerceIn(0, frames - 1) else 0
    Canvas(Modifier.size(40.dp).testTag(GameControlsTags.panelPartyIcon(mon.name ?: ""))) {
        if (sheet != null && !sheet.isRecycled) {
            val side = minOf(frame, sheet.height)
            drawImage(
                image = sheet.asImageBitmap(),
                srcOffset = IntOffset(which * side, 0),
                srcSize = IntSize(side, side),
                dstSize = IntSize(size.width.toInt(), size.height.toInt()),
                filterQuality = FilterQuality.None,
            )
        }
    }
}

/** A bar that says the health at a glance; the colour carries the warning. */
@Composable
private fun HealthBar(mon: PartyMon, modifier: Modifier = Modifier) {
    val fraction = mon.fraction
    val colour = when {
        mon.isFainted -> Pixel.Danger
        fraction <= 0.25f -> Pixel.Danger
        fraction <= 0.5f -> Pixel.Accent
        else -> Pixel.Success
    }
    Box(modifier.height(6.dp).background(Pixel.InputBg)) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(fraction).background(colour))
    }
}

/** The bag, pocket by pocket, the way the game's own bag groups it. */
@Composable
private fun BagPage(companion: Companion?) {
    val bag = companion?.bag.orEmpty()
    if (companion == null || bag.isEmpty()) {
        PanelEmpty("The game has not published a bag yet.")
        return
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        var pocket = -1
        bag.forEach { item ->
            if (item.pocket != pocket) {
                pocket = item.pocket
                Text(
                    companion.pocketName(pocket).uppercase(),
                    style = MaterialTheme.typography.labelLarge,
                    color = Pixel.TextFaint,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
            BagRow(item)
        }
    }
}

@Composable
private fun BagRow(item: BagItem) {
    Row(
        Modifier.fillMaxWidth().background(Pixel.Panel).padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            item.name?.takeIf { it.isNotBlank() } ?: "---",
            style = MaterialTheme.typography.bodyMedium,
            color = Pixel.Text,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        Text("×${item.quantity}", style = MaterialTheme.typography.labelLarge, color = Pixel.Accent)
    }
}

/** The dex: how much of it the player has seen and caught. */
@Composable
private fun DexPage(companion: Companion?) {
    val seen = companion?.dexSeen
    val owned = companion?.dexOwned
    Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        if (seen == null && owned == null) {
            PanelEmpty("This game does not publish a Pokédex.")
            return@Column
        }
        DexCounter("SEEN", seen, Pixel.TextDim)
        DexCounter("CAUGHT", owned, Pixel.Accent)
    }
}

@Composable
private fun DexCounter(label: String, value: Int?, colour: androidx.compose.ui.graphics.Color) {
    Column(Modifier.fillMaxWidth().pixelPanel(Pixel.Panel, Pixel.Border).padding(14.dp)) {
        Text(label, style = MaterialTheme.typography.labelLarge, color = Pixel.TextFaint)
        Text(
            value?.toString() ?: "--",
            style = MaterialTheme.typography.headlineLarge,
            color = colour,
        )
    }
}

/** Where the player is, and what they have: the page the old pause menu never had. */
@Composable
private fun InfoPage(companion: Companion?) {
    val data = companion
    if (data == null || !data.isKnown) {
        PanelEmpty("The game has not published anything yet.")
        return
    }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        InfoRow("PLAYER", data.game)
        InfoRow("MAP", data.map)
        InfoRow("MONEY", data.money?.let { "₽$it" })
        InfoRow("BADGES", data.badges?.let { "$it" })
        InfoRow("PLAY TIME", data.playtime)
    }
}

@Composable
private fun InfoRow(label: String, value: String?) {
    Row(Modifier.fillMaxWidth().padding(vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, style = MaterialTheme.typography.labelLarge, color = Pixel.TextFaint, modifier = Modifier.width(120.dp))
        Text(
            value?.takeIf { it.isNotBlank() } ?: "—",
            style = MaterialTheme.typography.bodyLarge,
            color = Pixel.Text,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun PanelEmpty(message: String) {
    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Text(message, style = MaterialTheme.typography.bodyMedium, color = Pixel.TextFaint)
    }
}

@Composable
private fun PanelHint(label: String) {
    Text(label, color = Pixel.TextFaint, style = MaterialTheme.typography.bodySmall)
}

@Composable
private fun <T> PanelGrid(
    items: List<T>,
    modifier: Modifier = Modifier,
    minWidth: Float = 48f,
    button: @Composable (T, Modifier) -> Unit,
) {
    if (items.isEmpty()) return
    BoxWithConstraints(modifier.fillMaxWidth()) {
        val columns = PanelLayout.rowPlan(maxWidth.value, items.size, minTouchDp = minWidth, gapDp = 6f).columns
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (row in items.chunked(columns)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (item in row) button(item, Modifier.weight(1f))
                }
            }
        }
    }
}

/** The panel and the main Extra Keys bar are independent holders of the same key. */
@Composable
private fun PanelShortcut(shortcut: Shortcut, controls: GameControls, enabled: Boolean, modifier: Modifier) {
    var held by remember(shortcut.scancode) { mutableStateOf(false) }
    fun send(down: Boolean) {
        controls.onScreenEvents(controls.session.panelBar(shortcut.scancode, down))
        held = down
    }
    val interaction = if (enabled) {
        Modifier.pointerInput(controls, shortcut.scancode) {
            detectTapGestures(onPress = {
                send(true)
                try {
                    tryAwaitRelease()
                } finally {
                    send(false)
                }
            })
        }.semantics {
            role = Role.Button
            contentDescription = "Key ${shortcut.label}"
            onClick {
                send(true)
                send(false)
                true
            }
        }
    } else Modifier
    Box(
        modifier.height(48.dp).pixelPanel(
            if (held && enabled) Pixel.PanelActive else Pixel.Panel,
            if (held && enabled) Pixel.Accent else Pixel.Border,
        ).then(interaction).testTag(PanelTags.shortcut(shortcut.scancode)),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            shortcut.label, color = if (enabled) Pixel.Text else Pixel.TextFaint,
            style = MaterialTheme.typography.labelLarge, maxLines = 1, overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
    }
}
