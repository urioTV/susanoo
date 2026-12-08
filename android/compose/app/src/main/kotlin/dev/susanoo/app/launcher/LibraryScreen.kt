package dev.susanoo.app.launcher

import android.view.KeyEvent
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import dev.susanoo.app.data.GameEntry
import dev.susanoo.app.data.GameLibrary
import dev.susanoo.app.data.LibraryLayout
import dev.susanoo.app.data.LibrarySection
import dev.susanoo.app.data.LibrarySort
import dev.susanoo.app.data.LibraryView
import java.io.File

/** Side margin shared by the header and the content. */
private val Margin = 14.dp

/** Gap between two cards or rows. */
private val Gap = 12.dp

/**
 * A browsable game shelf under the library/favorites tabs, with a compact
 * list as an alternative view. Scan, folder management, sort and view live
 * behind MENU rather than competing with the games.
 *
 * Empty and failed states say why (no storage access, nothing scanned yet, no
 * favorites, no match, a damaged file) and offer the action that fixes them.
 */
@Composable
fun LibraryScreen(
    controller: LauncherController,
    onPlay: (String) -> Unit,
    onAllowAccess: () -> Unit,
) {
    val settings = controller.effectiveSettings
    val sort = LibrarySort.fromKey(settings.sort)
    val layout = LibraryLayout.fromKey(settings.view)
    val library: GameLibrary? = controller.library
    val section = controller.section
    val search = controller.search
    var menuOpen by rememberSaveable { mutableStateOf(false) }
    var contextGame by remember { mutableStateOf<GameEntry?>(null) }
    var restoreGameFocus by remember { mutableStateOf<(() -> Unit)?>(null) }

    fun closeGameActions(restore: Boolean = true) {
        contextGame = null
        if (restore) restoreGameFocus?.invoke()
        restoreGameFocus = null
    }

    val games: List<GameEntry> = remember(library, section, sort, search) {
        library?.let { LibraryView.arrange(it, section, sort, search) }.orEmpty()
    }
    val listState = rememberLazyListState()
    val selectedTab = remember { FocusRequester() }
    var heroGame by remember { mutableStateOf<GameEntry?>(null) }
    var enterShelf by remember { mutableStateOf<() -> Unit>({}) }

    // The list returns to the first row the player saw; the shelf always opens on
    // the first game, where the focus and the hero picture start.
    val restored = controller.restoredScroll
    LaunchedEffect(restored, games.size) {
        if (restored != null && games.isNotEmpty() && layout == LibraryLayout.LIST) {
            listState.scrollToItem(restored.coerceAtMost(games.lastIndex))
            controller.consumeRestoredScroll()
        }
    }
    LaunchedEffect(listState, restored, layout) {
        if (restored == null && layout == LibraryLayout.LIST) {
            snapshotFlow { listState.firstVisibleItemIndex }.collect { controller.rememberScroll(it) }
        }
    }
    // The library opens on its tabs, never in the search field: a pad press then
    // browses the games instead of typing into the field.
    LaunchedEffect(Unit) { runCatching { selectedTab.requestFocus() } }
    LaunchedEffect(games, section) {
        if (games.firstOrNull()?.id != heroGame?.id && games.isEmpty()) heroGame = null
        if (heroGame == null) heroGame = games.firstOrNull()
    }
    val notice = controller.notice
    LaunchedEffect(notice) {
        if (notice != null) controller.fadeNotice(notice)
    }

    val pickerStart = FolderBrowser.startDirectory(File("/storage"))
    val manual = sort == LibrarySort.MANUAL
    val emptyReason = library?.let {
        LauncherRules.emptyReason(it, section, search, controller.storageAccess, games.size)
    }

    BackHandler(enabled = menuOpen || contextGame != null) {
        if (contextGame != null) closeGameActions() else menuOpen = false
    }

    Box(Modifier.fillMaxSize().testTag(LauncherTags.LIBRARY_SCREEN)) {
        if (layout == LibraryLayout.GRID && section == LibrarySection.LIBRARY) {
            HeroBackdrop(heroGame)
        }
        Column(Modifier.fillMaxSize()) {
            Header(
                section = section,
                library = library,
                search = search,
                onSearch = controller::changeSearch,
                onSection = controller::selectSection,
                onMenu = { menuOpen = true },
                selectedTab = selectedTab,
                onShelf = {
                    val canEnter = layout == LibraryLayout.GRID && controller.libraryError == null &&
                        emptyReason == null && games.isNotEmpty()
                    if (canEnter) enterShelf()
                    canEnter
                },
            )

            if (!controller.storageAccess) {
                AccessBanner(onAllowAccess)
            }

            Box(Modifier.weight(1f).fillMaxWidth()) {
                val error = controller.libraryError
                when {
                    error != null -> LibraryError(
                        message = error,
                        onRetry = controller::reload,
                        onSettings = controller::openSettings,
                    )
                    library == null -> Loading()
                    emptyReason != null -> EmptyState(
                        reason = emptyReason,
                        scanning = controller.scanProgress != null,
                        storageAccess = controller.storageAccess,
                        onScan = controller::scan,
                        onAddFolder = { controller.openPicker(LauncherScreen.LIBRARY, pickerStart) },
                        onClearSearch = { controller.changeSearch("") },
                        onShowLibrary = { controller.selectSection(LibrarySection.LIBRARY) },
                    )
                    else -> Collection(
                        games = games,
                        layout = layout,
                        manual = manual,
                        listState = listState,
                        onTabs = selectedTab::requestFocus,
                        onHero = { heroGame = it },
                        registerEntry = { enterShelf = it },
                        search = search,
                        onPlay = onPlay,
                        onFavorite = controller::toggleFavorite,
                        onMove = { id, other -> controller.swapOrder(id, other) },
                        onContext = { game, restore ->
                            contextGame = game
                            restoreGameFocus = restore
                        },
                    )
                }
            }
        }

        val scanning = controller.scanProgress
        if (scanning != null || notice != null) {
            NoticeToast(
                notice = notice,
                scanning = scanning,
                onDismiss = controller::dismissNotice,
                modifier = Modifier.align(Alignment.BottomCenter).padding(horizontal = 20.dp, vertical = 10.dp),
            )
        }

        AnimatedVisibility(
            visible = menuOpen,
            enter = slideInVertically { it } + fadeIn(tween(180)),
            exit = slideOutVertically { it } + fadeOut(tween(140)),
        ) {
            LibraryMenu(
                sort = sort,
                layout = layout,
                scanning = controller.scanProgress != null,
                onScan = {
                    menuOpen = false
                    controller.scan()
                },
                onAddFolder = {
                    menuOpen = false
                    controller.openPicker(LauncherScreen.LIBRARY, pickerStart)
                },
                onSettings = {
                    menuOpen = false
                    controller.openSettings()
                },
                onSort = controller::setSort,
                onLayout = controller::setLayout,
                onClose = { menuOpen = false },
            )
        }

        val sheetGame = remember { mutableStateOf<GameEntry?>(null) }
        contextGame?.let { sheetGame.value = it }
        AnimatedVisibility(
            visible = contextGame != null,
            enter = fadeIn(tween(140)) + slideInVertically(tween(180)) { it / 6 },
            exit = fadeOut(tween(120)) + slideOutVertically(tween(140)) { it / 8 },
        ) {
            sheetGame.value?.let { game ->
            val index = games.indexOfFirst { it.id == game.id }
            GameContextMenu(
                game = game,
                onRun = {
                    closeGameActions()
                    onPlay(game.id)
                },
                onFavorite = {
                    closeGameActions(restore = section != LibrarySection.FAVORITES)
                    controller.toggleFavorite(game.id)
                },
                onRemove = {
                    closeGameActions(restore = false)
                    controller.removeFromLibrary(game.id)
                },
                onEarlier = if (manual && index > 0) {
                    { controller.swapOrder(game.id, games[index - 1].id); closeGameActions() }
                } else null,
                onLater = if (manual && index in 0 until games.lastIndex) {
                    { controller.swapOrder(game.id, games[index + 1].id); closeGameActions() }
                } else null,
                onClose = { closeGameActions() },
            )
            }
        }
    }
}

// ------------------------------------------------------------------- header

@Composable
private fun Header(
    section: LibrarySection,
    library: GameLibrary?,
    search: String,
    onSearch: (String) -> Unit,
    onSection: (LibrarySection) -> Unit,
    onMenu: () -> Unit,
    selectedTab: FocusRequester,
    onShelf: () -> Boolean,
) {
    val window = LocalWindowInfo.current.containerSize
    val landscape = window.width > window.height
    val showLogo = with(androidx.compose.ui.platform.LocalDensity.current) {
        window.width.toDp() >= 380.dp
    }

    Column(Modifier.fillMaxWidth().padding(top = 4.dp)) {
        Row(
            verticalAlignment = Alignment.Top,
            modifier = Modifier.fillMaxWidth().height(Touch).padding(start = Margin, end = 10.dp),
        ) {
            if (showLogo) {
                LogoMark(modifier = Modifier.padding(top = 2.dp), dimension = 26.dp)
                Spacer(Modifier.width(10.dp))
            }
            val tabWidth = if (landscape) Modifier.width(110.dp) else Modifier.weight(1f)
            SectionTab(
                section = LibrarySection.LIBRARY,
                count = library?.size ?: 0,
                active = section == LibrarySection.LIBRARY,
                onClick = { onSection(LibrarySection.LIBRARY) },
                onShelf = onShelf,
                modifier = if (section == LibrarySection.LIBRARY) tabWidth.focusRequester(selectedTab) else tabWidth,
            )
            Spacer(Modifier.width(8.dp))
            SectionTab(
                section = LibrarySection.FAVORITES,
                count = library?.favorites()?.size ?: 0,
                active = section == LibrarySection.FAVORITES,
                onClick = { onSection(LibrarySection.FAVORITES) },
                onShelf = onShelf,
                modifier = if (section == LibrarySection.FAVORITES) tabWidth.focusRequester(selectedTab) else tabWidth,
            )
            Spacer(Modifier.width(8.dp))
            if (landscape) {
                SearchBar(
                    value = search,
                    onChange = onSearch,
                    height = Touch,
                    onShelf = onShelf,
                    modifier = Modifier.weight(1.1f).padding(end = 10.dp),
                )
            }
            PixelButton(
                label = "MENU",
                tag = LauncherTags.LIBRARY_MENU,
                onClick = onMenu,
                minWidth = 76.dp,
                height = Touch,
                modifier = Modifier.width(76.dp),
            )
        }
        if (landscape) {
            Spacer(Modifier.height(14.dp))
        } else {
            Spacer(Modifier.height(14.dp))
            SearchBar(
                value = search,
                onChange = onSearch,
                height = LargeTouch,
                onShelf = onShelf,
                modifier = Modifier.fillMaxWidth().padding(horizontal = Margin),
            )
            Spacer(Modifier.height(15.dp))
        }
        Box(
            Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(Pixel.Border.copy(alpha = 0.45f)),
        )
    }
}

/** A section tab: a label, its count, and an accent underline when active. */
@Composable
private fun SectionTab(
    section: LibrarySection,
    count: Int,
    active: Boolean,
    onClick: () -> Unit,
    onShelf: () -> Boolean,
    modifier: Modifier = Modifier,
) {
    val source = remember { MutableInteractionSource() }
    val focused by source.collectIsFocusedAsState()
    val label = if (section == LibrarySection.FAVORITES) "FAVORITES" else "GAMES"
    val selected = animateFloatAsState(
        if (active) 1f else 0f,
        spring(stiffness = Spring.StiffnessMediumLow),
    )
    val labelColour by animateColorAsState(
        when {
            active -> Pixel.Text
            focused -> Pixel.TextDim
            else -> Pixel.TextFaint
        },
        spring(stiffness = Spring.StiffnessMediumLow),
    )

    Box(
        modifier
            .height(Touch)
            .onPreviewKeyEvent { event ->
                val key = event.nativeKeyEvent
                key.keyCode == KeyEvent.KEYCODE_DPAD_DOWN && key.action == KeyEvent.ACTION_DOWN && onShelf()
            }
            .pixelFocusOutline(focused)
            .testTag(
                if (section == LibrarySection.FAVORITES) LauncherTags.TAB_FAVORITES else LauncherTags.TAB_LIBRARY,
            )
            .selectable(
                selected = active,
                role = Role.Tab,
                interactionSource = source,
                indication = null,
                onClick = onClick,
            ),
    ) {
        Row(
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier.fillMaxSize(),
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.bodyLarge,
                fontWeight = if (active) androidx.compose.ui.text.font.FontWeight.Bold else null,
                color = labelColour,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (count > 0) {
                Spacer(Modifier.width(7.dp))
                Text(
                    text = count.toString(),
                    style = MaterialTheme.typography.bodySmall,
                    color = Pixel.TextFaint,
                    maxLines = 1,
                )
            }
        }
        Box(
            Modifier
                .align(Alignment.BottomCenter)
                .fillMaxWidth(selected.value)
                .height(3.dp)
                .background(Pixel.Accent),
        )
    }
}

@Composable
private fun SearchBar(
    value: String,
    onChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    height: Dp = LargeTouch,
    onShelf: () -> Boolean = { false },
) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically) {
        PixelTextField(
            value = value,
            onValueChange = onChange,
            tag = LauncherTags.SEARCH,
            placeholder = "Search games...",
            height = height,
            // Down (or Back) out of the search goes straight to the games it found.
            onLeave = { if (it == FocusDirection.Down || it == null) onShelf() else false },
            modifier = Modifier.weight(1f),
        )
        if (value.isNotEmpty()) {
            Spacer(Modifier.width(6.dp))
            PixelButton(
                label = "X",
                tag = LauncherTags.SEARCH_CLEAR,
                onClick = { onChange("") },
                contentDescription = "Clear search",
                minWidth = Touch,
                height = height,
            )
        }
    }
}

// ------------------------------------------------------------------ content

@Composable
private fun Loading() {
    Column(
        modifier = Modifier.fillMaxSize().testTag(LauncherTags.LOADING),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        PixelSpinner()
        Text(
            "Loading library",
            style = MaterialTheme.typography.bodyMedium,
            color = Pixel.TextDim,
            modifier = Modifier.padding(top = 12.dp),
        )
    }
}

@Composable
private fun AccessBanner(onAllowAccess: () -> Unit) {
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = Margin, vertical = 8.dp)
            .pixelPanel(Pixel.Panel, Pixel.Danger)
            .padding(12.dp)
            .testTag(LauncherTags.ACCESS_BANNER),
    ) {
        Text(
            "STORAGE ACCESS NEEDED",
            style = MaterialTheme.typography.titleMedium,
            color = Pixel.Danger,
        )
        Text(
            "Games are read from shared storage, so the library cannot find them yet.",
            style = MaterialTheme.typography.bodySmall,
            color = Pixel.TextDim,
            modifier = Modifier.padding(top = 4.dp),
        )
        PixelButton(
            label = "ALLOW ACCESS",
            tag = LauncherTags.ALLOW_ACCESS,
            onClick = onAllowAccess,
            primary = true,
            minWidth = 190.dp,
            height = Touch,
            modifier = Modifier.padding(top = 8.dp),
        )
    }
}

@Composable
private fun LibraryError(message: String, onRetry: () -> Unit, onSettings: () -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(16.dp),
        verticalArrangement = Arrangement.Center,
    ) {
        ErrorPanel(
            title = "The library file was not read",
            message = message,
            tag = LauncherTags.ERROR_PANEL,
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                PixelButton(
                    label = "RETRY",
                    tag = LauncherTags.ERROR_RETRY,
                    onClick = onRetry,
                    primary = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                PixelButton(
                    label = "SETTINGS",
                    tag = LauncherTags.ERROR_SETTINGS,
                    onClick = onSettings,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

@Composable
private fun EmptyState(
    reason: EmptyReason,
    scanning: Boolean,
    storageAccess: Boolean,
    onScan: () -> Unit,
    onAddFolder: () -> Unit,
    onClearSearch: () -> Unit,
    onShowLibrary: () -> Unit,
) {
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        EmptyArt()
        Spacer(Modifier.height(14.dp))
        val (title, text) = when (reason) {
            EmptyReason.NO_STORAGE_ACCESS -> "No games to show" to
                "Allow access to shared storage above to let Susanoo find games."
            EmptyReason.LIBRARY_EMPTY -> "No games yet" to
                if (storageAccess) {
                    "Press SCAN LIBRARY to search shared storage, or add a folder that holds games."
                } else {
                    "Allow access to shared storage first, then scan."
                }
            EmptyReason.NO_FAVORITES -> "No favorites yet" to
                "Tap the star on a game to keep it here."
            EmptyReason.NO_MATCHES -> "No matches" to
                "Nothing matches the search. Clear it to see every game."
        }
        Text(
            title,
            style = MaterialTheme.typography.titleLarge,
            color = Pixel.Text,
            textAlign = TextAlign.Center,
            modifier = Modifier.testTag(LauncherTags.EMPTY_TITLE),
        )
        Text(
            text,
            style = MaterialTheme.typography.bodyMedium,
            color = Pixel.TextDim,
            textAlign = TextAlign.Center,
            modifier = Modifier.padding(top = 6.dp, bottom = 18.dp),
        )
        when (reason) {
            EmptyReason.NO_STORAGE_ACCESS -> Unit
            EmptyReason.LIBRARY_EMPTY -> {
                PixelButton(
                    label = "SCAN",
                    tag = LauncherTags.EMPTY_ACTION,
                    onClick = onScan,
                    primary = true,
                    enabled = storageAccess && !scanning,
                    minWidth = 210.dp,
                    height = 52.dp,
                )
                Spacer(Modifier.height(8.dp))
                PixelButton(
                    label = "ADD FOLDER",
                    tag = LauncherTags.EMPTY_ADD_FOLDER,
                    onClick = onAddFolder,
                    minWidth = 210.dp,
                    height = 52.dp,
                )
            }
            EmptyReason.NO_MATCHES -> PixelButton(
                label = "CLEAR SEARCH",
                tag = LauncherTags.EMPTY_ACTION,
                onClick = onClearSearch,
                minWidth = 210.dp,
                height = 52.dp,
            )
            EmptyReason.NO_FAVORITES -> PixelButton(
                label = "SHOW LIBRARY",
                tag = LauncherTags.EMPTY_ACTION,
                onClick = onShowLibrary,
                minWidth = 210.dp,
                height = 52.dp,
            )
        }
    }
}

@Composable
private fun Collection(
    games: List<GameEntry>,
    layout: LibraryLayout,
    manual: Boolean,
    listState: LazyListState,
    onTabs: () -> Boolean,
    onHero: (GameEntry) -> Unit,
    registerEntry: (() -> Unit) -> Unit,
    search: String,
    onPlay: (String) -> Unit,
    onFavorite: (String) -> Unit,
    onMove: (String, String) -> Unit,
    onContext: (GameEntry, (() -> Unit)?) -> Unit,
) {
    Column(Modifier.fillMaxSize()) {
        if (search.isNotBlank()) {
            Text(
                text = "${games.size} shown for \"${search.trim()}\"",
                style = MaterialTheme.typography.bodySmall,
                color = Pixel.TextFaint,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .padding(start = Margin, end = Margin, top = 8.dp)
                    .testTag(LauncherTags.COUNT),
            )
        }
        if (layout == LibraryLayout.GRID) {
            Column(Modifier.fillMaxSize()) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
            GameShelf(
                games = games,
                onPlay = onPlay,
                onFavorite = onFavorite,
                onContext = onContext,
                onTabs = onTabs,
                onFocusGame = onHero,
                registerEntry = registerEntry,
            )
            }
            }
        } else {
            LazyColumn(
                state = listState,
                contentPadding = PaddingValues(start = Margin, end = Margin, top = 10.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(Gap),
                modifier = Modifier.fillMaxSize().testTag(LauncherTags.GAME_LIST),
            ) {
                itemsIndexed(games, key = { _, game -> game.id }) { index, game ->
                    GameListRow(
                        game = game,
                        manual = manual,
                        canEarlier = index > 0,
                        canLater = index < games.lastIndex,
                        onPlay = { onPlay(game.id) },
                        onFavorite = { onFavorite(game.id) },
                        onEarlier = { onMove(game.id, games[index - 1].id) },
                        onLater = { onMove(game.id, games[index + 1].id) },
                        onContext = { onContext(game, null) },
                    )
                }
            }
        }
    }
}

// -------------------------------------------------------------------- menus

/** The bottom sheet behind MENU: scan, add folder, sort, view and settings. */
@Composable
private fun LibraryMenu(
    sort: LibrarySort,
    layout: LibraryLayout,
    scanning: Boolean,
    onScan: () -> Unit,
    onAddFolder: () -> Unit,
    onSettings: () -> Unit,
    onSort: (LibrarySort) -> Unit,
    onLayout: (LibraryLayout) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val window = LocalWindowInfo.current.containerSize
    val landscape = window.width > window.height
    BoxWithConstraints(Modifier.fillMaxSize()) {
        Box(
            Modifier
                .fillMaxSize()
                .background(Color.Black.copy(alpha = 150f / 255f))
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = onClose,
                ),
        )
        Column(
            modifier
                .fillMaxWidth()
                .heightIn(max = maxHeight * 0.9f)
                .pixelPanel(Pixel.Panel, Pixel.Border)
                .padding(horizontal = Margin, vertical = 10.dp)
                .verticalScroll(rememberScrollState())
                .testTag(LauncherTags.LIBRARY_MENU_SHEET),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth().height(Touch),
            ) {
                Text(
                    "MENU",
                    style = MaterialTheme.typography.titleMedium,
                    color = Pixel.Text,
                    modifier = Modifier.weight(1f),
                )
                PixelButton(
                    label = "CLOSE",
                    tag = LauncherTags.MENU_CLOSE,
                    onClick = onClose,
                    minWidth = 88.dp,
                    height = Touch,
                )
            }
            Spacer(Modifier.height(4.dp))
            if (landscape) {
                Row(Modifier.fillMaxWidth()) {
                    Column(Modifier.weight(1f).padding(end = 14.dp)) {
                        ScanActions(scanning, onScan, onAddFolder)
                        Spacer(Modifier.height(16.dp))
                        SettingsRow(onSettings)
                    }
                    Column(Modifier.weight(1f)) {
                        SortChoices(sort, onSort)
                        Spacer(Modifier.height(14.dp))
                        ViewChoices(layout, onLayout)
                    }
                }
            } else {
                ScanActions(scanning, onScan, onAddFolder)
                Spacer(Modifier.height(16.dp))
                SortChoices(sort, onSort)
                Spacer(Modifier.height(16.dp))
                ViewChoices(layout, onLayout)
                Spacer(Modifier.height(16.dp))
                SettingsRow(onSettings)
            }
            Spacer(Modifier.height(4.dp))
        }
    }
}

@Composable
private fun ScanActions(
    scanning: Boolean,
    onScan: () -> Unit,
    onAddFolder: () -> Unit,
) {
    PixelButton(
        label = "SCAN LIBRARY",
        tag = LauncherTags.MENU_SCAN,
        onClick = onScan,
        enabled = !scanning,
        primary = true,
        height = 52.dp,
        modifier = Modifier.fillMaxWidth(),
    )
    Spacer(Modifier.height(8.dp))
    PixelButton(
        label = "ADD FOLDER",
        tag = LauncherTags.MENU_ADD_FOLDER,
        onClick = onAddFolder,
        height = 52.dp,
        modifier = Modifier.fillMaxWidth(),
    )
}

@Composable
private fun SettingsRow(onSettings: () -> Unit) {
    PixelButton(
        label = "SETTINGS",
        tag = LauncherTags.MENU_SETTINGS,
        onClick = onSettings,
        height = 52.dp,
        modifier = Modifier.fillMaxWidth(),
    )
}

/** Sort as four chips, two per line: the current one is the accent. */
@Composable
private fun SortChoices(sort: LibrarySort, onSort: (LibrarySort) -> Unit) {
    SectionLabel("Sort")
    LibrarySort.entries.chunked(2).forEach { line ->
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
            line.forEach { option ->
                PixelChip(
                    label = option.label,
                    tag = LauncherTags.MENU_SORT_PREFIX + option.key,
                    selected = sort == option,
                    onClick = { onSort(option) },
                    modifier = Modifier.weight(1f),
                )
            }
            if (line.size == 1) Spacer(Modifier.weight(1f))
        }
        Spacer(Modifier.height(8.dp))
    }
}

/** Shelf or list, preserving the stored grid key for older installs. */
@Composable
private fun ViewChoices(layout: LibraryLayout, onLayout: (LibraryLayout) -> Unit) {
    SectionLabel("View")
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
        PixelChip(
            label = "SHELF",
            tag = LauncherTags.MENU_VIEW_PREFIX + LibraryLayout.GRID.key,
            selected = layout == LibraryLayout.GRID,
            onClick = { onLayout(LibraryLayout.GRID) },
            modifier = Modifier.weight(1f),
        )
        PixelChip(
            label = "LIST",
            tag = LauncherTags.MENU_VIEW_PREFIX + LibraryLayout.LIST.key,
            selected = layout == LibraryLayout.LIST,
            onClick = { onLayout(LibraryLayout.LIST) },
            modifier = Modifier.weight(1f),
        )
    }
}

/** The long-press menu of one game, the old context menu in a pixel panel. */
@Composable
private fun GameContextMenu(
    game: GameEntry,
    onRun: () -> Unit,
    onFavorite: () -> Unit,
    onRemove: () -> Unit,
    onEarlier: (() -> Unit)?,
    onLater: (() -> Unit)?,
    onClose: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val initialFocus = remember { FocusRequester() }
    LaunchedEffect(game.id) { initialFocus.requestFocus() }
    BoxWithConstraints(Modifier.fillMaxSize()) {
        Box(
            Modifier
                .fillMaxSize()
                .background(Color.Black.copy(alpha = 150f / 255f))
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = onClose,
                ),
        )
        Column(
            modifier
                .fillMaxWidth()
                .heightIn(max = maxHeight * 0.9f)
                .pixelPanel(Pixel.Panel, Pixel.Border)
                .padding(horizontal = Margin, vertical = 10.dp)
                .verticalScroll(rememberScrollState())
                .testTag(LauncherTags.gameMenu(game.id)),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.fillMaxWidth().height(Touch),
            ) {
                Text(
                    game.displayTitle().uppercase(),
                    style = MaterialTheme.typography.titleMedium,
                    color = Pixel.Text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                PixelButton("CLOSE", LauncherTags.MENU_CLOSE, onClose, minWidth = 88.dp, height = Touch)
            }
            Spacer(Modifier.height(4.dp))
            PixelButton(
                label = "RUN",
                tag = LauncherTags.run(game.id),
                onClick = onRun,
                primary = true,
                height = 52.dp,
                modifier = Modifier.fillMaxWidth().focusRequester(initialFocus),
            )
            Spacer(Modifier.height(8.dp))
            PixelButton(
                label = if (game.favorite) "REMOVE FROM FAVORITES" else "ADD TO FAVORITES",
                tag = LauncherTags.favoriteMenu(game.id),
                onClick = onFavorite,
                height = 52.dp,
                modifier = Modifier.fillMaxWidth(),
            )
            if (onEarlier != null || onLater != null) {
                Spacer(Modifier.height(8.dp))
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    PixelButton("MOVE LEFT", LauncherTags.earlier(game.id), { onEarlier?.invoke() },
                        Modifier.weight(1f), enabled = onEarlier != null)
                    PixelButton("MOVE RIGHT", LauncherTags.later(game.id), { onLater?.invoke() },
                        Modifier.weight(1f), enabled = onLater != null)
                }
            }
            Spacer(Modifier.height(8.dp))
            PixelButton(
                label = "REMOVE FROM LIBRARY",
                tag = LauncherTags.remove(game.id),
                onClick = onRemove,
                height = 52.dp,
                modifier = Modifier.fillMaxWidth(),
            )
            Spacer(Modifier.height(4.dp))
        }
    }
}

/** The short-lived notice above the gesture bar; errors stay until dismissed. */
@Composable
private fun NoticeToast(
    notice: Notice?,
    scanning: ScanProgress?,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val warning = notice?.error == true && scanning == null
    val border = if (warning) Pixel.Danger else Pixel.Border
    val colour = when {
        warning -> Pixel.Danger
        scanning != null -> Pixel.Accent
        else -> Pixel.TextDim
    }
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = modifier
            .fillMaxWidth()
            .pixelPanel(Pixel.Panel, border)
            .padding(start = 14.dp, end = 4.dp, top = 4.dp, bottom = 4.dp)
            .testTag(LauncherTags.NOTICE),
    ) {
        if (scanning != null) {
            PixelSpinner(dimension = 16.dp)
            Spacer(Modifier.width(8.dp))
        }
        Text(
            text = if (scanning != null) {
                "Scanning for games... ${scanning.visited} folders checked"
            } else {
                notice?.message.orEmpty()
            },
            style = MaterialTheme.typography.bodySmall,
            color = colour,
            modifier = Modifier
                .weight(1f)
                .padding(vertical = 8.dp)
                .then(if (scanning != null) Modifier.testTag(LauncherTags.SCAN_PROGRESS) else Modifier),
        )
        if (scanning == null) {
            PixelIconButton(
                tag = LauncherTags.NOTICE_DISMISS,
                contentDescription = "Dismiss notice",
                onClick = onDismiss,
                surface = false,
                modifier = Modifier.size(Touch),
            ) {
                Text(
                    "X",
                    style = MaterialTheme.typography.labelLarge,
                    color = Pixel.Text,
                )
            }
        }
    }
}
