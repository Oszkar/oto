import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../state/breakpoints.dart';
import '../../state/commands.dart';
import '../../state/household.dart';
import '../../state/model/group_state.dart';
import '../../state/selected_source.dart';
import '../../theme/oto_colors.dart';
import '../../theme/tokens.dart';
import '../shell/nav.dart';
import '../widgets/album_art.dart';
import '../widgets/mute_button.dart';
import '../widgets/oto_icon.dart';
import '../widgets/oto_slider.dart';

/// A multi-room synchrony group rendered as ONE merged card. Ported from the
/// design-system `V3GroupCard` (+ `V3RoomLevel`). A group is one source: the
/// header shows the coordinator's name, a member-count badge, the shared
/// now-playing, and ONE resume/pause transport. Volume is the per-room
/// exception, so the body nests a group-master slider plus each member's level.
///
/// A header menu (always present) opens the group editor (host = coordinator) -
/// the entry point for join/leave and Ungroup all. The per-room levels cap at
/// [_maxLevels] visible rows; past that, an overflow button opens the same
/// editor while the group-master stays reachable.
class GroupCard extends ConsumerWidget {
  const GroupCard({super.key, required this.groupId});

  final String groupId;

  /// Visible per-room level rows before the overflow button kicks in. From the
  /// JSX `MAXR = 4`.
  static const int _maxLevels = 4;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final oto = context.oto;
    final group = ref.watch(householdProvider.select((h) => h.groups[groupId]));
    if (group == null) return const SizedBox.shrink();

    final canResume = group.hasActiveStream;
    final playing = group.transport == PlaybackState.playing;
    // On wide the header is a select-in-place target for the detail pane, and
    // the selected group is accent-bordered. On phone it opens Now Playing.
    // Only the header is tappable - the volume section below keeps its own
    // slider hit targets, matching RoomCard/RoomRow's tap scoping.
    final wide = context.isWide;
    final selected = wide && ref.watch(resolvedSourceProvider) == groupId;

    return Container(
      decoration: BoxDecoration(
        color: oto.surface,
        border: Border.all(color: selected ? oto.accent : oto.line),
        borderRadius: BorderRadius.circular(Radius_.card16),
      ),
      clipBehavior: Clip.antiAlias,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          InkWell(
            onTap: () => openSource(context, ref, groupId),
            borderRadius: BorderRadius.vertical(
              top: Radius.circular(Radius_.card16 - 1),
            ),
            child: _header(context, ref, group, canResume, playing),
          ),
          _volumeSection(context, ref, group),
        ],
      ),
    );
  }

  Widget _header(
    BuildContext context,
    WidgetRef ref,
    GroupState group,
    bool canResume,
    bool playing,
  ) {
    final oto = context.oto;
    // Coordinator's room name titles the card; the count badge + levels list
    // convey membership, so the title never truncates by group size.
    final hostName = ref.watch(
      householdProvider.select((h) => h.rooms[group.coordinatorId]?.name),
    );
    final track = group.track;
    return Padding(
      padding: const EdgeInsets.all(Space.gutter12),
      child: Row(
        children: [
          AlbumArt(track?.artUri, size: 46),
          const SizedBox(width: 11),
          Expanded(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Flexible(
                      child: Text(
                        hostName ?? 'Group',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyles.titleCard,
                      ),
                    ),
                    const SizedBox(width: Space.sm6),
                    _countBadge(context, group.memberIds.length),
                  ],
                ),
                const SizedBox(height: 2),
                Text(
                  _nowPlayingLine(group),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: TextStyles.caption.copyWith(color: oto.inkMute),
                ),
              ],
            ),
          ),
          const SizedBox(width: Space.md8),
          // Resume-only transport: present ONLY when the group has an active
          // stream, matching the room widgets.
          if (canResume)
            IconButton(
              key: Key('group-play-$groupId'),
              tooltip: playing ? 'Pause group' : 'Play group',
              onPressed: () => ref
                  .read(playbackControllerProvider)
                  .togglePlay(
                    group.id,
                    group.transport ?? PlaybackState.paused,
                  ),
              icon: Container(
                width: 34,
                height: 34,
                decoration: BoxDecoration(
                  color: oto.fill,
                  border: Border.all(color: oto.line),
                  borderRadius: BorderRadius.circular(Radius_.pill999),
                ),
                alignment: Alignment.center,
                child: OtoIcon(
                  playing ? 'pause' : 'play',
                  size: 15,
                  color: oto.ink,
                ),
              ),
            ),
          // Always-present group menu: opens the editor (join/leave + Ungroup
          // all). The overflow button only appears past _maxLevels members, so
          // without this a small group (the common case) had no path to the
          // editor and could never be ungrouped.
          IconButton(
            key: Key('group-open-$groupId'),
            tooltip: 'Group options',
            onPressed: () => openGroupEditor(context, group.coordinatorId),
            icon: OtoIcon('more', size: 18, color: oto.ink2),
          ),
        ],
      ),
    );
  }

  /// The `link` icon + member count pill (JSX accent-soft badge).
  Widget _countBadge(BuildContext context, int count) {
    final oto = context.oto;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: Space.sm6, vertical: 1),
      decoration: BoxDecoration(
        color: oto.accentSoft,
        borderRadius: BorderRadius.circular(Radius_.xs4),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          OtoIcon('link', size: 9, color: oto.accent),
          const SizedBox(width: 3),
          Text('$count', style: TextStyles.badge.copyWith(color: oto.accent)),
        ],
      ),
    );
  }

  String _nowPlayingLine(GroupState group) {
    final track = group.track;
    if (group.hasActiveStream && track?.title != null) {
      final artist = track?.artist;
      return artist != null ? '${track!.title} - $artist' : track!.title!;
    }
    return 'Idle';
  }

  Widget _volumeSection(BuildContext context, WidgetRef ref, GroupState group) {
    final oto = context.oto;
    final visible = group.memberIds.take(_maxLevels).toList();
    final overflow = group.memberIds.length - visible.length;
    return Container(
      // Literal 14/14 horizontal+bottom padding from the JSX section block; no
      // single token matches the asymmetric 12/14/14 inset.
      padding: const EdgeInsets.fromLTRB(
        Space.card14,
        Space.gutter12,
        Space.card14,
        Space.card14,
      ),
      decoration: BoxDecoration(
        border: Border(top: BorderSide(color: oto.line)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          _groupMaster(context, ref, group),
          const SizedBox(height: Space.gutter12),
          Text(
            'ROOM LEVELS',
            style: TextStyles.overline.copyWith(color: oto.inkMute),
          ),
          for (final id in visible) ...[
            const SizedBox(height: 9),
            _roomLevel(context, ref, id),
          ],
          if (overflow > 0) ...[
            const SizedBox(height: 9),
            _overflowButton(context, overflow, group.coordinatorId),
          ],
        ],
      ),
    );
  }

  Widget _groupMaster(BuildContext context, WidgetRef ref, GroupState group) {
    final oto = context.oto;
    // A group command is dispatched to its coordinator, so an unreachable
    // coordinator means the command cannot land - match the per-room controls,
    // which already gate on `online`, instead of offering a control that is
    // known to fail.
    final coordinatorOnline = ref.watch(
      householdProvider.select(
        (h) => h.rooms[group.coordinatorId]?.online ?? true,
      ),
    );
    final hasVolume = group.groupVolume != null;
    final value = (group.groupVolume ?? 0) / 100;
    final ctrl = ref.read(groupingControllerProvider);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            MuteButton(
              key: Key('group-mute-$groupId'),
              muted: group.groupMuted,
              enabled: coordinatorOnline,
              size: 14,
              color: oto.ink2,
              label: 'group',
              onToggle: () =>
                  ctrl.setGroupMute(groupId, !(group.groupMuted ?? false)),
            ),
            const SizedBox(width: Space.md8),
            Text(
              'GROUP VOLUME',
              style: TextStyles.overline.copyWith(color: oto.ink2),
            ),
            const Spacer(),
            SizedBox(
              width: 22,
              child: Text(
                hasVolume ? '${group.groupVolume}' : '–',
                textAlign: TextAlign.right,
                style: TextStyles.caption.copyWith(
                  fontFamily: Fonts.mono,
                  // GeistMono ships 400 + 500 only; w600 silently falls back.
                  fontWeight: FontWeight.w500,
                  color: oto.ink2,
                ),
              ),
            ),
          ],
        ),
        const SizedBox(height: 1),
        Opacity(
          opacity: (group.groupMuted ?? false) ? 0.45 : 1,
          child: OtoSlider(
            key: Key('group-volume-$groupId'),
            value: value,
            // Group-master routes through the GroupingController, never per-room.
            onChanged: hasVolume
                ? (v) => ctrl.setGroupVolume(groupId, (v * 100).round())
                : null,
            onChangeEnd: hasVolume
                ? (v) => ctrl.setGroupVolumeEnd(groupId, (v * 100).round())
                : null,
          ),
        ),
      ],
    );
  }

  /// One per-room level row (JSX `V3RoomLevel`): name + that room's own slider.
  /// The slider routes through the per-room [PlaybackController], NOT the group
  /// master. A member id missing from `rooms` renders nothing.
  Widget _roomLevel(BuildContext context, WidgetRef ref, String roomId) {
    final oto = context.oto;
    final room = ref.watch(householdProvider.select((h) => h.rooms[roomId]));
    if (room == null) return const SizedBox.shrink();

    final hasVolume = room.volume != null;
    // Live even when the member is offline (#104): this slider targets that
    // exact speaker id, so it is this row's one command-issuing control - the
    // only way an offline member's health can be observed to recover
    // in-session (mirrors RoomCard/RoomRow). Unlike the group-master mute
    // above, which is gated on the COORDINATOR's health because a group
    // command can only ever land there, a per-room command genuinely targets
    // this member and can succeed even while its coordinator or siblings are
    // still down.
    final enabled = hasVolume;
    final value = (room.volume ?? 0) / 100;
    final ctrl = ref.read(playbackControllerProvider);
    return Row(
      // Keyed by room, not position: `memberIds` carries topology order, which
      // can reorder across a re-pull. Without a key, element reuse is positional
      // and a drag in flight would keep running against whatever room landed on
      // that index - putting the volume on the wrong speaker.
      key: Key('room-level-$roomId'),
      children: [
        SizedBox(
          // JSX fixes the name column at 92px so sliders align.
          width: 92,
          child: Text(
            room.name,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: TextStyles.caption.copyWith(color: oto.ink2),
          ),
        ),
        const SizedBox(width: Space.lg10),
        Expanded(
          child: OtoSlider(
            value: value,
            onChanged: enabled
                ? (v) => ctrl.setVolume(roomId, (v * 100).round())
                : null,
            onChangeEnd: enabled
                ? (v) => ctrl.setVolumeEnd(roomId, (v * 100).round())
                : null,
          ),
        ),
        const SizedBox(width: Space.lg10),
        SizedBox(
          width: 22,
          child: Text(
            hasVolume ? '${room.volume}' : '–',
            textAlign: TextAlign.right,
            style: TextStyles.caption.copyWith(
              fontFamily: Fonts.mono,
              color: oto.inkMute,
            ),
          ),
        ),
      ],
    );
  }

  /// "+N more · Edit" overflow entry - opens the group editor seeded with the
  /// group's coordinator so the user can see and edit all members.
  Widget _overflowButton(
    BuildContext context,
    int overflow,
    String coordinatorId,
  ) {
    final oto = context.oto;
    return Align(
      alignment: Alignment.centerLeft,
      child: InkWell(
        key: Key('group-more-$groupId'),
        onTap: () => openGroupEditor(context, coordinatorId),
        child: Container(
          height: Sizes.touchTarget44,
          alignment: Alignment.centerLeft,
          child: Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(
                '+$overflow more ${overflow == 1 ? 'room' : 'rooms'}',
                style: TextStyles.caption.copyWith(
                  fontWeight: FontWeight.w600,
                  color: oto.accent,
                ),
              ),
              Text(
                ' · Edit',
                style: TextStyles.caption.copyWith(color: oto.inkMute),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
