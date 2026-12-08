package dev.susanoo.app.controls

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The D-pad's direction nodes: the semantics the parity harness taps.
 *
 * The pad's hit region for a direction is a wedge, so a rectangle cannot
 * describe it exactly. These tests pin the compromise: each node states its own
 * direction truthfully (its centre resolves to it), the four never overlap, they
 * stay inside the D-pad's drawn box, and they follow the same geometry the
 * drawing does.
 */
class PadDirectionNodesTest {
    private val surfaces = listOf(
        PadSurface(411.4f, 915.8f),
        PadSurface(915f, 411f),
        PadSurface(360f, 740f),
        PadSurface(400f, 250f),
    )

    private fun directionAt(centre: Pair<Float, Float>, surface: PadSurface, pad: FreePad, scale: Float): Int? {
        val (cx, cy) = pad.dpadCentre(surface)
        val radius = pad.dpadDrawRadius(scale).coerceAtLeast(1f)
        return directionAt((centre.first - cx) / radius, (centre.second - cy) / radius)
    }

    @Test
    fun theFourDirectionsAreNamedAndBittedLikeTheEngine() {
        val nodes = FreePad.defaultPortrait().dpadDirectionNodes(PadSurface(411f, 916f), 1f)
        assertEquals(DPAD_DIRECTIONS, nodes.map { it.name })
        assertEquals(listOf(DIR_UP, DIR_DOWN, DIR_LEFT, DIR_RIGHT), nodes.map { it.bit })
        for (node in nodes) {
            assertEquals("game-controls-dpad-${node.name}", PadTags.dpadDirection(node.name))
        }
    }

    @Test
    fun everyNodeCentreHitsTheDpadAndStatesItsOwnDirection() {
        for (surface in surfaces) {
            for (layout in listOf(FreePad.defaultPortrait(), FreePad.defaultLandscape(), FreePad.rgssFullPortrait())) {
                val geometry = PadGeometry(layout, surface, 1f)
                val nodes = layout.dpadDirectionNodes(surface, geometry.drawnScale)
                assertEquals(4, nodes.size)
                for (node in nodes) {
                    val centre = node.bounds.centreX to node.bounds.centreY
                    assertEquals(
                        "${node.name} on $surface at ${geometry.drawnScale}",
                        PadHit.Dpad,
                        layout.hit(centre.first, centre.second, surface, geometry.drawnScale),
                    )
                    assertEquals(
                        "${node.name} on $surface",
                        node.bit,
                        directionAt(centre, surface, layout, geometry.drawnScale),
                    )
                }
            }
        }
    }

    @Test
    fun theNodesNeverOverlapAndStayInsideTheDpadsBox() {
        for (surface in surfaces) {
            for (scale in listOf(1f, 0.6f, 0.3f, 1.35f)) {
                val pad = FreePad.defaultPortrait()
                val nodes = pad.dpadDirectionNodes(surface, scale)
                val (cx, cy) = pad.dpadCentre(surface)
                val radius = pad.dpadDrawRadius(scale)
                for (node in nodes) {
                    val bounds = node.bounds
                    // Inside the D-pad's square box.
                    assertTrue("${node.name} leaves the box", bounds.left >= cx - radius - 1e-3f)
                    assertTrue("${node.name} leaves the box", bounds.right <= cx + radius + 1e-3f)
                    assertTrue("${node.name} leaves the box", bounds.top >= cy - radius - 1e-3f)
                    assertTrue("${node.name} leaves the box", bounds.bottom <= cy + radius + 1e-3f)
                    // Inside its drawn circle too, so a tap there cannot be mistaken
                    // for empty space.
                    for (corner in listOf(
                        bounds.left to bounds.top,
                        bounds.right to bounds.top,
                        bounds.left to bounds.bottom,
                        bounds.right to bounds.bottom,
                    )) {
                        val dx = corner.first - cx
                        val dy = corner.second - cy
                        assertTrue(
                            "${node.name} corner $corner outside the circle at scale $scale",
                            kotlin.math.sqrt(dx * dx + dy * dy) <= radius + 1e-3f,
                        )
                    }
                }
                for (first in nodes.indices) {
                    for (second in first + 1 until nodes.size) {
                        val a = nodes[first].bounds
                        val b = nodes[second].bounds
                        val overlaps = a.left < b.right - 1e-3f && b.left < a.right - 1e-3f &&
                            a.top < b.bottom - 1e-3f && b.top < a.bottom - 1e-3f
                        assertTrue("${nodes[first].name}/${nodes[second].name} overlap", !overlaps)
                    }
                }
            }
        }
    }

    @Test
    fun theNodesFollowTheScaleAndThePreviewGeometry() {
        val pad = FreePad.defaultPortrait()
        val surface = PadSurface(411f, 916f)
        val full = pad.dpadDirectionNodes(surface, 1f)
        val half = pad.dpadDirectionNodes(surface, 0.5f)
        for (index in full.indices) {
            assertEquals(full[index].bounds.width / 2f, half[index].bounds.width, 1e-4f)
            // Same centre, smaller box: the node shrinks with the pad.
            val (cxFull, cyFull) = pad.dpadCentre(surface)
            val (cxHalf, cyHalf) = pad.dpadCentre(surface)
            assertEquals(cxFull, cxHalf, 1e-4f)
            assertEquals(cyFull, cyHalf, 1e-4f)
        }

        // The editor's preview uses the same function on its own geometry, so a
        // node there states the same direction.
        val box = PadSurface(280f, 623f)
        val preview = PadPreviewGeometry.geometry(pad, box, Orientation.PORTRAIT, 1f)
        for (node in pad.dpadDirectionNodes(box, preview.drawnScale)) {
            assertEquals(
                node.bit,
                directionAt(node.bounds.centreX to node.bounds.centreY, box, pad, preview.drawnScale),
            )
        }
    }

    @Test
    fun theShowPadInsetIsADensityIndependentTouchMargin() {
        // The harness may convert this to pixels with the density it reports.
        assertEquals(24f, SHOW_PAD_INSET_DP, 0f)
        assertEquals(58.5f, SHOW_PAD_INSET_DP * 2.4375f, 1e-3f)
        assertNotNull(SHOW_PAD_DESCRIPTION)
        assertTrue(SHOW_PAD_DESCRIPTION.isNotEmpty())
    }
}
