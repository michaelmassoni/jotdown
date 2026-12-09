package io.github.michaelmassoni.jotdown.opencloud

import org.junit.Assert.assertEquals
import org.junit.Test

class FnvTest {
    /** Must match `core::sync::content_hash` (see its `hash_is_stable` test). */
    @Test
    fun matchesRust() {
        assertEquals(0xa430d84680aabd0buL, SyncEngine.fnv("hello".toByteArray()).toULong())
        // Hashing in chunks gives the same value.
        val b = "hello".toByteArray()
        val first = SyncEngine.fnv(b, 2)
        assertEquals(SyncEngine.fnv(b).toULong(), SyncEngine.fnv(b.copyOfRange(2, 5), 3, first).toULong())
    }
}
