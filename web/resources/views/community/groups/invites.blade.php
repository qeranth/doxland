@use('App\View\Format')
@use('App\View\Groups')
@extends('layouts.site')
@php
    $invitesList = array_values(array_filter(Groups::list($invites ?? []), static fn (Groups $group): bool => $group->invited && $group->family === 'group'));
@endphp

@section('title', __('community.groups.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'groups')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
<div class="panel cm-page dm-page" data-groups="invites" data-me="{{ is_string($me ?? null) ? $me : '' }}" data-api="{{ url('/j/dm') }}">
<h2>{{ __('community.groups.title') }}</h2>
@include('community.groups.partials.tabs', ['groupsTab' => 'invites', 'groupsInvites' => count($invitesList)])
<noscript><p class="hint">{{ __('community.messages.nojs') }}</p></noscript>
@if ($invitesList === [])
<x-empty :text="__('community.groups.invites_empty')" />
@else
<ol class="plist dm-list" aria-label="{{ __('community.groups.invites_label') }}">
@foreach ($invitesList as $invite)
<li data-group-invite data-gid="{{ $invite->gid }}" data-epoch="{{ $invite->epoch }}" data-state-version="{{ $invite->stateVersion }}">
<p class="t grp-row"><span class="grp-av" aria-hidden="true" data-group-avatar></span><bdi data-group-name>{{ __('community.groups.untitled') }}</bdi></p>
<p class="m"><bdi>{{ trans_choice('community.groups.members_count', $invite->members, ['count' => Format::number($invite->members)]) }}</bdi><bdi data-group-inviter hidden></bdi></p>
<p class="meta" data-group-preview hidden></p>
<div class="actions js-only">
<button type="button" class="btn primary" data-group-join="{{ $invite->gid }}"><span class="w-set"><span>[&nbsp;{{ __('community.groups.join') }}&nbsp;]</span><span aria-hidden="true">[&nbsp;{{ __('community.groups.joined_state') }}&nbsp;]</span></span></button>
<button type="button" class="btn" data-group-decline="{{ $invite->gid }}">[&nbsp;{{ __('community.groups.decline') }}&nbsp;]</button>
<label class="check"><input type="checkbox" data-group-never="{{ $invite->gid }}">{{ __('community.groups.never_again') }}</label>
</div>
</li>
@endforeach
</ol>
@endif
</div>
@endsection
