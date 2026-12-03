@use('App\View\Format')
@use('App\View\Groups')
@use('App\View\JsonScript')
@php
    $chatLines = [
        'records_failed' => __('community.groups.records_failed'),
        'waiting_keys' => __('community.groups.waiting_keys'),
        'setting_up' => __('community.messages.setting_up'),
        'offline' => __('community.messages.offline'),
        'too_fast' => __('community.messages.too_fast'),
        'photos_uploading' => __('community.messages.photos_uploading'),
        'device_removed' => __('community.messages.device_removed'),
        'devices_full' => __('community.messages.devices_full'),
        'full' => __('community.groups.full'),
        'suspended' => __('community.groups.suspended'),
        'off' => __('community.messages.off'),
    ];
@endphp
<div class="panel cm-page dm-page dm-conv" data-group data-gid="{{ $chatGroup->gid }}" data-family="{{ $chatGroup->family }}" data-role="{{ $chatGroup->role }}" data-epoch="{{ $chatGroup->epoch }}" data-state-version="{{ $chatGroup->stateVersion }}" @if ($chatGroup->crewTag !== null) data-tag="{{ $chatGroup->crewTag }}" @endif data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}" @if ($chatGroup->rotationDue) data-rotation-due="1" @endif>
@if ($chatGroup->family === 'group')
<p class="dm-back"><a href="{{ url('/groups') }}">{{ __('community.groups.back') }}</a></p>
<div class="dm-top">
<h2 class="grp-row"><span class="grp-av grp-av-big" aria-hidden="true" data-group-avatar></span><bdi data-group-name>{{ __('community.groups.untitled') }}</bdi></h2>
<x-menu :label="__('common.menu.more')">
<li><a href="{{ $chatGroup->url('/members') }}">{{ __('community.groups.members') }}</a></li>
@if ($chatGroup->manager())
<li><a href="{{ $chatGroup->url('/settings') }}">{{ __('community.groups.settings') }}</a></li>
@endif
<li><form method="post" action="{{ $chatGroup->url('/'.($chatGroup->muted ? 'unmute' : 'mute')) }}">@csrf<button type="submit" class="linkish" aria-pressed="{{ $chatGroup->muted ? 'true' : 'false' }}">{{ $chatGroup->muted ? __('community.groups.unmute') : __('community.groups.mute') }}</button></form></li>
<li><a href="{{ $chatGroup->url('/report') }}">{{ __('community.groups.report') }}</a></li>
<li class="sep" role="separator"></li>
@if ($chatGroup->role === 'owner')
<li><a href="{{ $chatGroup->url('/settings') }}#ownership">{{ __('community.groups.leave') }}<span class="sub">{{ __('community.groups.owner_leave') }}</span></a></li>
@else
<li class="js-only"><button type="button" class="linkish danger" data-group-leave data-confirm="{{ __('community.groups.leave_confirm') }}">{{ __('community.groups.leave') }}</button></li>
@endif
</x-menu>
</div>
<p class="meta" data-group-topic hidden></p>
<p class="meta"><a href="{{ $chatGroup->url('/members') }}">{{ trans_choice('community.groups.members_count', $chatGroup->members, ['count' => Format::number($chatGroup->members)]) }}</a></p>
<p class="hint">{{ __('community.groups.history_note') }}</p>
@else
<p class="hint">{{ __('community.crews.chat_history') }}</p>
@endif
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
<ol class="dm-thread" aria-label="{{ __('community.groups.chat') }}" aria-live="polite" data-group-thread data-user-content></ol>
@include('community.messages.partials.composer', ['composeLines' => $chatLines, 'composeShown' => [], 'composePhotos' => true, 'composeField' => __('community.messages.field'), 'composeQueued' => ''])
<script type="application/json" id="doxland-group-words">{{ JsonScript::encode(Groups::words()) }}</script>
</div>
