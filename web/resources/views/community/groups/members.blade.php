@use('App\View\Groups')
@use('App\View\JsonScript')
@use('App\View\NameRef')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $groupView = Groups::from($group ?? null);
    $groupMembers = [];
    $groupPending = [];
    foreach (Rows::items($members ?? []) as $groupMember) {
        $groupRef = NameRef::from(data_get($groupMember, 'user'));
        $groupRole = data_get($groupMember, 'role');
        if ($groupRef === null) {
            continue;
        }
        $groupRow = ['ref' => $groupRef, 'role' => is_string($groupRole) && in_array($groupRole, Groups::ROLES, true) ? $groupRole : 'member'];
        if (data_get($groupMember, 'state') === 'invited') {
            $groupPending[] = $groupRow;
        } else {
            $groupMembers[] = $groupRow;
        }
    }
    $groupMine = auth()->user()?->username;
@endphp

@section('title', __('community.groups.members'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@if ($groupView === null)
<x-empty :text="__('community.groups.deleted')" />
@else
<div class="panel cm-page dm-page" data-group data-gid="{{ $groupView->gid }}" data-family="{{ $groupView->family }}" data-role="{{ $groupView->role }}" data-epoch="{{ $groupView->epoch }}" data-state-version="{{ $groupView->stateVersion }}" data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}" data-view="members">
<p class="dm-back"><a href="{{ $groupView->url() }}">&lt;-&nbsp;<bdi data-group-name>{{ __('community.groups.untitled') }}</bdi></a></p>
<h2>{{ __('community.groups.members') }}</h2>
<ol class="plist crew-members" aria-label="{{ __('community.groups.members') }}">
@foreach ($groupMembers as $groupRow)
@php($groupName = $groupRow['ref']->username)
<li{{ NameRef::rowClass($groupRow['ref']) }} data-member="{{ $groupName }}" data-role="{{ $groupRow['role'] }}">
<p class="crew-member"><x-name :user="$groupRow['ref']" context="list" /> <span class="tag">{{ __('community.groups.roles.'.$groupRow['role']) }}</span></p>
@if ($groupName !== $groupMine)
<div class="actions js-only">
<button type="button" class="linkish" data-member-safety data-user="{{ $groupName }}">[&nbsp;{{ __('community.groups.safety') }}&nbsp;]</button>
@if ($groupView->role === 'owner' || ($groupView->role === 'admin' && $groupRow['role'] === 'member'))
<x-menu :label="__('common.menu.more')" :hint="__('public.profile.more_hint', ['name' => $groupName])">
@if ($groupView->role === 'owner')
<li><button type="button" class="linkish" data-group-role="{{ $groupRow['role'] === 'admin' ? 'member' : 'admin' }}" data-user="{{ $groupName }}">{{ $groupRow['role'] === 'admin' ? __('community.groups.make_member') : __('community.groups.make_admin') }}</button></li>
<li><button type="button" class="linkish" data-group-transfer="{{ $groupName }}" data-confirm="{{ __('community.groups.transfer_confirm', ['name' => $groupName]) }}">{{ __('community.groups.transfer') }}</button></li>
<li class="sep" role="separator"></li>
@endif
<li><button type="button" class="linkish danger" data-group-remove="{{ $groupName }}" data-confirm="{{ __('community.groups.remove_confirm', ['name' => $groupName]) }}">{{ __('community.groups.remove') }}</button></li>
</x-menu>
@endif
</div>
@endif
<p class="meta" data-member-key-changed hidden>{{ __('community.groups.key_changed') }}@if ($groupView->manager()) <button type="button" class="linkish" data-group-reaffirm="{{ $groupName }}">[&nbsp;{{ __('community.groups.confirm') }}&nbsp;]</button>@endif</p>
</li>
@endforeach
</ol>
<x-pager :next="$next ?? null" />
@if ($groupView->manager())
<h3>{{ __('community.groups.add_friends') }}</h3>
@if ($groupView->members >= Groups::MEMBERS_MAX)
<p class="meta">{{ __('community.groups.full') }}</p>
@else
@include('community.groups.partials.picker', ['pickerFriends' => $friends ?? [], 'pickerMode' => 'group-add', 'pickerLabels' => [__('community.groups.add'), __('community.groups.added_state')], 'pickerEmpty' => __('community.groups.no_friends')])
<h3>{{ __('community.groups.invite') }}</h3>
<form class="form narrow js-only" data-group-invite>
<div class="field">
<label for="group-invite">{{ __('community.messages.username') }}</label>
<span class="inline-ctl"><input type="text" id="group-invite" required minlength="3" maxlength="24" pattern="[a-z0-9_]{3,24}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" aria-describedby="group-invite-hint"><button type="submit" class="btn" disabled><span class="w-set"><span>[&nbsp;{{ __('community.groups.invite') }}&nbsp;]</span><span aria-hidden="true">[&nbsp;{{ __('community.groups.invited_state') }}&nbsp;]</span></span></button></span>
<span class="hint" id="group-invite-hint">{{ __('community.groups.invite_hint') }}</span>
</div>
<p class="meta" role="status" aria-live="polite" data-group-status></p>
</form>
@endif
@if ($groupPending !== [])
<h3>{{ __('community.groups.pending') }}</h3>
<ul class="acct-rows">
@foreach ($groupPending as $groupRow)
<li class="acct-line"><span><x-name :user="$groupRow['ref']" context="list" /></span>
<button type="button" class="linkish js-only" data-group-cancel="{{ $groupRow['ref']->username }}">[&nbsp;{{ __('community.groups.cancel') }}&nbsp;]</button></li>
@endforeach
</ul>
@endif
@endif
<script type="application/json" id="doxland-group-words">{{ JsonScript::encode(Groups::words()) }}</script>
</div>
@endif
@endsection
