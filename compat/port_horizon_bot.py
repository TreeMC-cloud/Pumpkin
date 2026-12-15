"""Adapt the pinned HorizonBot bundle to the pinned Detimes engine."""

from pathlib import Path


def replace_checked(path, edits):
    text = path.read_text(encoding="utf-8")
    for original, replacement in edits:
        if original not in text:
            raise ValueError(f"{path}: compatibility anchor missing: {original}")
        text = text.replace(original, replacement)
    path.write_text(text, encoding="utf-8")


glue = Path("ports/horizon-bot/helpers/glue.rs")
replace_checked(
    glue,
    [
        # This engine exposes the Hub's guests directly.
        (".hub.guest_by_uuid(", ".hub.guests.iter().find(|guest| guest.uuid == "),
        # The same ticket API handles both acquiring and releasing tickets.
        (
            'game.native_chunk_load_release("horizonbot:spawn", &k.0, [k.1, k.2])',
            'game.native_force_chunk_in("horizonbot:spawn", &k.0, [k.1, k.2], false)',
        ),
        (
            'game.native_chunk_load_request("horizonbot:spawn", dim, chunk)',
            'game.native_force_chunk_in("horizonbot:spawn", dim, chunk, true)',
        ),
        (
            "game.native_chunk_is_loaded(dim, chunk)",
            "chunk_loaded(game, dim, chunk)",
        ),
        # The bundle already queues a teleport if the join cannot specify a position.
        (
            "Some((dim, pos, yaw)) => game.native_expect_fake_player_at(&name, dim, *pos, *yaw),",
            "Some(_) => { game.native_expect_fake_player(&name, true); false },",
        ),
        (
            "let placed = game.native_expect_fake_player_at(name, &at, pos.to_array(), 0.0);",
            "let placed = false; // This engine applies the existing deferred teleport.",
        ),
        (
            "fn admit_queued(game: &mut Game<'_>) {",
            """fn chunk_loaded(game: &Game<'_>, dimension: &str, [x, z]: [i32; 2]) -> bool {
    let dim = match dimension {
        "minecraft:overworld" => super::Dim::Overworld,
        "minecraft:the_nether" => super::Dim::Nether,
        "minecraft:the_end" => super::Dim::End,
        _ => return false,
    };
    if dim == game.dim {
        game.world.chunks.contains_key(&(x, z))
    } else {
        game.levels.parked_world(dim)
            .is_some_and(|world| world.chunks.contains_key(&(x, z)))
    }
}

fn admit_queued(game: &mut Game<'_>) {""",
        ),
    ],
)

replace_checked(
    Path("engine/crates/horizon-client/src/game/native_server.rs"),
    [
        (
            "    /// A system line in that player's chat,",
            """    pub(super) fn native_server_player(&self, uuid: u128) -> Option<NativeServerPlayer> {
        let host = self.lan.as_ref()?;
        let guest = host.hub.guests.iter().find(|g| g.uuid == uuid && g.placed)?;
        Some(server_player(host, guest))
    }
    /// A system line in that player's chat,""",
        )
    ],
)
