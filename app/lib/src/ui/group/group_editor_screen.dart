import 'package:material_ui/material_ui.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../../state/commands.dart';
import '../../state/group_editor.dart';
import '../../state/household.dart';
import '../../state/model/group_state.dart';
import '../../state/model/room_state.dart';
import '../../theme/oto_colors.dart';
import '../../theme/tokens.dart';
import '../shell/oto_scaffold.dart';
import '../shell/responsive_pop.dart';
import '../widgets/oto_icon.dart';
import '../widgets/pane_dismiss.dart';

/// Embeddable group editor content. Lets the user pick which rooms join the host
/// group. Ported from the design-system `V3Group`. No Stereo-pair button
/// (backend-true: oto has no stereo-pair API).
///
/// Chrome-free (no `OtoScaffold`): [GroupEditorScreen] wraps this for the phone
/// route, and on wide layouts the same body renders inside a centered dialog.
/// The header dismiss control is a [PaneDismiss] driven by [onDismiss].
///
/// Selection state lives in [groupEditorSelectionProvider]. Save computes a
/// [MembershipDiff] and fires [GroupingController.joinGroup] /
/// [GroupingController.leaveGroup] per the diff, then pops. Ungroup-all first
/// asks for confirmation, then leaves every non-host current member and pops.
class GroupEditorBody extends ConsumerStatefulWidget {
  const GroupEditorBody({super.key, required this.hostId, this.onDismiss});

  final String hostId;
  final VoidCallback? onDismiss;

  @override
  ConsumerState<GroupEditorBody> createState() => _GroupEditorBodyState();
}

class _GroupEditorBodyState extends ConsumerState<GroupEditorBody> {
  // Own controller so this scrollable never contends with another primary
  // scrollable (e.g. the wide NowPlayingPane) for the app-wide
  // PrimaryScrollController - see responsive_pop.dart's sibling fix.
  final _scrollController = ScrollController();

  @override
  void dispose() {
    _scrollController.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final hostId = widget.hostId;
    final household = ref.watch(householdProvider);
    final selection = ref.watch(groupEditorSelectionProvider(hostId));

    // Resolve the host group so we know current members and the selection count.
    final hostGroupId = household.rooms[hostId]?.groupId;
    final hostGroup = hostGroupId == null
        ? null
        : household.groups[hostGroupId];
    final currentMembers = hostGroup?.memberIds.toSet() ?? {hostId};

    final conflicts = roomsWithConflict(
      household,
      host: hostId,
      selected: selection,
    );

    // Sort for a stable list: rooms.values follows map insertion order, which
    // can reshuffle across state updates. Sort by name, id as tie-breaker
    // (mirrors the Home screen's deterministic ordering).
    final roomList = household.rooms.values.toList()
      ..sort((a, b) {
        final byName = a.name.compareTo(b.name);
        return byName != 0 ? byName : a.id.compareTo(b.id);
      });

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        _Header(
          hostId: hostId,
          selectedCount: selection.length,
          onDismiss: widget.onDismiss,
          onSave: () => _onSave(context, currentMembers),
        ),
        Expanded(
          child: Scrollbar(
            controller: _scrollController,
            child: ListView.builder(
              controller: _scrollController,
              itemCount: roomList.length,
              itemBuilder: (context, i) {
                final room = roomList[i];
                return _RoomRow(
                  room: room,
                  hostId: hostId,
                  hostGroup: hostGroup,
                  selected: selection.contains(room.id),
                  hasConflict: conflicts.contains(room.id),
                  onTap: () => ref
                      .read(groupEditorSelectionProvider(hostId).notifier)
                      .toggle(room.id),
                );
              },
            ),
          ),
        ),
        _Footer(
          canUngroupAll: currentMembers.any((member) => member != hostId),
          onUngroupAll: () => _confirmUngroupAll(context, currentMembers),
        ),
      ],
    );
  }

  void _onSave(BuildContext context, Set<String> currentMembers) {
    final hostId = widget.hostId;
    final selection = ref.read(groupEditorSelectionProvider(hostId));
    final diff = diffMembership(
      host: hostId,
      currentMembers: currentMembers,
      selected: selection,
    );
    // Fire-and-forget, matching the app's command pattern: GroupingController
    // owns the async lifecycle (retry + topology reconcile), so the editor
    // dispatches every join/leave and pops immediately rather than blocking on
    // each SOAP round-trip. Reading the controller also initializes the test
    // spy even on a no-op save.
    final grouping = ref.read(groupingControllerProvider);
    for (final room in diff.toJoin) {
      grouping.joinGroup(room, hostId);
    }
    for (final room in diff.toLeave) {
      grouping.leaveGroup(room);
    }
    Navigator.of(context).maybePop();
  }

  void _onUngroupAll(BuildContext context, Set<String> currentMembers) {
    final hostId = widget.hostId;
    final grouping = ref.read(groupingControllerProvider);
    for (final member in currentMembers) {
      if (member == hostId) continue;
      grouping.leaveGroup(member);
    }
    Navigator.of(context).maybePop();
  }

  Future<void> _confirmUngroupAll(
    BuildContext context,
    Set<String> currentMembers,
  ) async {
    final originalGroupId = ref
        .read(householdProvider)
        .rooms[widget.hostId]
        ?.groupId;
    final originalCoordinator = ref
        .read(householdProvider)
        .groups[originalGroupId]
        ?.coordinatorId;
    final roomsToUngroup = currentMembers
        .where((m) => m != widget.hostId)
        .length;
    if (roomsToUngroup == 0) return;

    final confirmed = await showModalBottomSheet<bool>(
      context: context,
      builder: (ctx) => _UngroupAllSheet(count: roomsToUngroup),
    );
    if (!context.mounted || confirmed != true) return;

    final household = ref.read(householdProvider);
    final currentGroup = household.groups[originalGroupId];
    final sameMembership =
        currentGroup != null &&
        currentGroup.coordinatorId == originalCoordinator &&
        household.rooms[widget.hostId]?.groupId == originalGroupId &&
        currentGroup.memberIds.length == currentMembers.length &&
        currentGroup.memberIds.every(currentMembers.contains) &&
        currentMembers.every(
          (id) => household.rooms[id]?.groupId == originalGroupId,
        );
    if (!sameMembership) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(
          content: Text('Rooms changed. Review the group and try again.'),
        ),
      );
      return;
    }
    _onUngroupAll(context, currentMembers);
  }
}

/// Full-screen group editor route (phone). On wide layouts the same content is
/// rendered by `GroupEditorBody` inside a centered dialog instead.
class GroupEditorScreen extends StatelessWidget {
  const GroupEditorScreen({super.key, required this.hostId});

  final String hostId;

  @override
  Widget build(BuildContext context) {
    if (context.checkResponsivePop()) return const SizedBox.shrink();
    return OtoScaffold(
      body: GroupEditorBody(
        hostId: hostId,
        onDismiss: () => Navigator.of(context).maybePop(),
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// Header: close button + centered title/subtitle + Save button
// ---------------------------------------------------------------------------

class _Header extends StatelessWidget {
  const _Header({
    required this.hostId,
    required this.selectedCount,
    required this.onDismiss,
    required this.onSave,
  });

  final String hostId;
  final int selectedCount;
  final VoidCallback? onDismiss;
  final VoidCallback onSave;

  @override
  Widget build(BuildContext context) {
    final oto = context.oto;
    return Padding(
      // JSX: `4px 18px 14px` with items centered.
      padding: const EdgeInsets.fromLTRB(
        Space.xs4,
        Space.xs4,
        Space.screen18,
        Space.card14,
      ),
      child: Row(
        children: [
          PaneDismiss(
            onDismiss: onDismiss,
            icon: 'x',
            tooltip: 'Close group editor',
            iconSize: 17,
            buttonKey: Key('group-close-$hostId'),
          ),
          Expanded(
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(
                  'Group rooms',
                  style: TextStyles.titleCard.copyWith(
                    fontWeight: FontWeight.w700,
                  ),
                ),
                const SizedBox(height: 1),
                Text(
                  '$selectedCount selected',
                  style: TextStyles.caption.copyWith(color: oto.inkMute),
                ),
              ],
            ),
          ),
          TextButton(
            key: const Key('group-save'),
            onPressed: onSave,
            style: TextButton.styleFrom(
              backgroundColor: oto.accent,
              foregroundColor: oto.onAccent,
              padding: const EdgeInsets.symmetric(
                horizontal: Space.card14,
                vertical: Space.md8,
              ),
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(Radius_.button12 - 2),
              ),
              textStyle: TextStyles.label,
              minimumSize: Size.zero,
              tapTargetSize: MaterialTapTargetSize.shrinkWrap,
            ),
            child: const Text('Save'),
          ),
        ],
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// One room row: checkbox + icon + name (+ HOST badge) + sub-line
// ---------------------------------------------------------------------------

class _RoomRow extends StatelessWidget {
  const _RoomRow({
    required this.room,
    required this.hostId,
    required this.hostGroup,
    required this.selected,
    required this.hasConflict,
    required this.onTap,
  });

  final RoomState room;
  final String hostId;

  /// The host's current group (null when the host has no group yet).
  final GroupState? hostGroup;

  final bool selected;
  final bool hasConflict;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final oto = context.oto;
    final isHost = room.id == hostId;

    // Sub-line text and color.
    final String subText;
    final Color subColor;
    if (hasConflict) {
      subText = 'Will stop current playback';
      subColor = oto.danger;
    } else {
      // Room is currently a member of the host group when the group exists and
      // contains this room.
      final members = hostGroup?.memberIds ?? <String>[];
      final isCurrentMember = members.contains(room.id);
      if (isCurrentMember && !isHost) {
        subText = 'Currently grouped';
        subColor = oto.inkMute;
      } else if (isHost) {
        subText = 'Hosting';
        subColor = oto.inkMute;
      } else if (!room.online) {
        subText = 'Unreachable';
        subColor = oto.inkMute;
      } else {
        subText = 'Idle';
        subColor = oto.inkMute;
      }
    }

    return Padding(
      padding: const EdgeInsets.fromLTRB(
        Space.screen18,
        Space.xs4,
        Space.screen18,
        Space.xs4,
      ),
      child: AnimatedContainer(
        duration: const Duration(milliseconds: 140),
        clipBehavior: Clip.antiAlias,
        decoration: BoxDecoration(
          color: selected ? oto.accentSoft : oto.surface,
          border: Border.all(
            color: selected ? oto.accent : oto.line,
            width: 1.2,
          ),
          borderRadius: BorderRadius.circular(Radius_.card16 - 2),
        ),
        child: InkWell(
          key: Key('group-row-${room.id}'),
          onTap: onTap,
          borderRadius: BorderRadius.circular(Radius_.card16 - 2),
          child: Padding(
            padding: const EdgeInsets.symmetric(
              horizontal: Space.card14,
              vertical: Space.gutter12,
            ),
            child: Row(
              children: [
                // Checkbox glyph: accent-filled when selected, outline when not.
                SizedBox(
                  key: Key('group-check-${room.id}'),
                  width: 20,
                  height: 20,
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: selected ? oto.accent : Colors.transparent,
                      border: Border.all(
                        color: selected ? oto.accent : oto.lineStrong,
                        width: 1.5,
                      ),
                      borderRadius: BorderRadius.circular(Radius_.xs4),
                    ),
                    child: selected
                        ? Center(
                            child: OtoIcon(
                              'check',
                              size: 12,
                              color: oto.onAccent,
                            ),
                          )
                        : const SizedBox.shrink(),
                  ),
                ),
                const SizedBox(width: Space.gutter12),
                OtoIcon(
                  room.kind == RoomKind.soundbar ? 'soundbar' : 'speaker',
                  size: 18,
                  color: oto.ink2,
                ),
                const SizedBox(width: Space.gutter12),
                Expanded(
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Flexible(
                            child: Text(
                              room.name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyles.titleCard.copyWith(
                                fontWeight: isHost
                                    ? FontWeight.w700
                                    : FontWeight.w600,
                              ),
                            ),
                          ),
                          if (isHost) ...[
                            const SizedBox(width: Space.md8),
                            _HostBadge(oto: oto),
                          ],
                        ],
                      ),
                      const SizedBox(height: 1),
                      Text(
                        subText,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyles.caption.copyWith(color: subColor),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _HostBadge extends StatelessWidget {
  const _HostBadge({required this.oto});

  final OtoColors oto;

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: Space.sm6, vertical: 2),
      decoration: BoxDecoration(
        color: oto.accent,
        borderRadius: BorderRadius.circular(Radius_.xs4),
      ),
      child: Text(
        'HOST',
        style: TextStyles.badge.copyWith(
          letterSpacing: 12 * 0.06,
          color: oto.onAccent,
        ),
      ),
    );
  }
}

// ---------------------------------------------------------------------------
// Footer: Ungroup-all button (no Stereo-pair - backend-true)
// ---------------------------------------------------------------------------

class _Footer extends StatelessWidget {
  const _Footer({required this.canUngroupAll, required this.onUngroupAll});

  final bool canUngroupAll;
  final Future<void> Function() onUngroupAll;

  @override
  Widget build(BuildContext context) {
    final oto = context.oto;
    return DecoratedBox(
      decoration: BoxDecoration(
        color: oto.surface,
        border: Border(top: BorderSide(color: oto.line)),
      ),
      child: Padding(
        padding: const EdgeInsets.fromLTRB(
          Space.screen18,
          Space.gutter12,
          Space.screen18,
          Space.section22,
        ),
        child: OutlinedButton(
          key: const Key('group-ungroup-all'),
          onPressed: canUngroupAll ? () => onUngroupAll() : null,
          style: OutlinedButton.styleFrom(
            foregroundColor: oto.danger,
            side: BorderSide(color: oto.line),
            padding: const EdgeInsets.symmetric(
              horizontal: Space.gutter12,
              vertical: Space.lg10,
            ),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(Radius_.button12 - 2),
            ),
            textStyle: TextStyles.label,
            minimumSize: const Size.fromHeight(0),
            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
          ),
          child: const Text('Ungroup all'),
        ),
      ),
    );
  }
}

class _UngroupAllSheet extends StatelessWidget {
  const _UngroupAllSheet({required this.count});

  final int count;

  @override
  Widget build(BuildContext context) {
    final oto = context.oto;
    final roomLabel = count == 1 ? 'room' : 'rooms';
    return SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(
          Space.screen18,
          Space.section22,
          Space.screen18,
          Space.section22,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Ungroup all rooms?', style: TextStyles.titleSection),
            const SizedBox(height: Space.md8),
            Text(
              'This will remove $count $roomLabel from this group. Playback may stop on rooms that leave.',
              style: TextStyles.body.copyWith(color: oto.inkMute),
            ),
            const SizedBox(height: Space.section22),
            FilledButton(
              key: const Key('group-confirm-ungroup-all'),
              onPressed: () => Navigator.of(context).pop(true),
              style: FilledButton.styleFrom(
                backgroundColor: oto.danger,
                foregroundColor: oto.onAccent,
                textStyle: TextStyles.label,
                padding: const EdgeInsets.symmetric(
                  horizontal: Space.gutter12,
                  vertical: Space.lg10,
                ),
                shape: RoundedRectangleBorder(
                  borderRadius: BorderRadius.circular(Radius_.button12 - 2),
                ),
              ),
              child: const Text('Ungroup all'),
            ),
            const SizedBox(height: Space.md8),
            TextButton(
              key: const Key('group-cancel-ungroup-all'),
              onPressed: () => Navigator.of(context).pop(false),
              style: TextButton.styleFrom(textStyle: TextStyles.label),
              child: const Text('Cancel'),
            ),
          ],
        ),
      ),
    );
  }
}
