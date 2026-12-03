@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\InboxLine')
@extends('layouts.site')

@section('title', __('community.inbox.title'))
@section('robots', 'noindex, nofollow')

@section('modules', 'inbox')

@php
    $remaining = is_int($unread ?? null) ? $unread : count($unreadAtLoad);
    $inboxChats = isset($messagesUnread) && is_int($messagesUnread) && $messagesUnread > 0 ? $messagesUnread : 0;
    $inboxGroups = isset($groupsUnread) && is_int($groupsUnread) && $groupsUnread > 0 ? $groupsUnread : 0;
    $inboxParts = array_values(array_filter([
        $inboxChats > 0 ? trans_choice('community.inbox.messages', $inboxChats, ['count' => Format::number($inboxChats)]) : null,
        $inboxGroups > 0 ? trans_choice('community.inbox.groups', $inboxGroups, ['count' => Format::number($inboxGroups)]) : null,
    ]));
    $locked = array_filter($items, static fn ($item): bool => $item->paste !== null && $item->paste->protected);
@endphp

@section('content')
<div class="panel cm-inbox">
<div class="cm-head">
<h2>{{ __('community.inbox.title') }}</h2>
@if ($remaining > 0)
<form method="post" action="{{ route('inbox.read') }}" class="inline-act">@csrf<input type="hidden" name="all" value="1"><button type="submit" class="linkish">[&nbsp;{{ __('community.inbox.mark_all') }}&nbsp;]</button></form>
@endif
</div>
@if ($inboxParts !== [])
<p class="cm-messages">{{ count($inboxParts) === 2 ? __('community.inbox.unread_line', ['conversations' => $inboxParts[0], 'groups' => $inboxParts[1]]) : $inboxParts[0] }}@if ($inboxChats > 0) <a class="nowrap" href="{{ url('/messages') }}">[&nbsp;{{ __('community.inbox.open_messages') }}&nbsp;]</a>@endif @if ($inboxGroups > 0) <a class="nowrap" href="{{ url('/groups') }}">[&nbsp;{{ __('community.inbox.open_groups') }}&nbsp;]</a>@endif</p>
@endif
@include('account.partials.keyring-island')
@if ($items === [])
<x-empty :text="__('community.inbox.empty')" />
@else
@if ($locked !== [])
<div class="acct-keyring" data-keyring-locked hidden>
<p class="notice notice-info">[*] {{ __('account.pastes.keyring_locked') }} <button type="button" class="linkish" data-keyring-unlock>[&nbsp;{{ __('account.pastes.keyring_unlock') }}&nbsp;]</button></p>
</div>
@endif
<ol class="cm-inbox-list" aria-label="{{ __('community.inbox.label') }}">
@foreach ($items as $item)
@php
    $fresh = in_array($item->id, $unreadAtLoad, true);
@endphp
<li @class(['cm-unread' => $fresh])>
<a class="cm-inbox-link" href="{{ InboxLine::url($item) }}"><span class="cm-dot" aria-hidden="true">{{ $fresh ? '*' : '' }}</span>@if ($fresh)<span class="sr-only">{{ __('community.inbox.unread') }}:</span> @endif<span class="cm-text">{{ InboxLine::text($item) }}</span></a>
<span class="cm-when">{{ When::html($item->updatedAt) }}</span>
@php($itemCrew = InboxLine::crew($item))
@if ($itemCrew !== null && InboxLine::key($item) === 'crew_invite')
<span class="actions cm-acts"><form method="post" action="{{ url('/crew/'.$itemCrew.'/join') }}">@csrf<x-button>{{ __('public.crew.join') }}</x-button></form><form method="post" action="{{ url('/crew/'.$itemCrew.'/invites/decline') }}">@csrf<x-button>{{ __('community.crews.decline') }}</x-button></form></span>
@elseif (InboxLine::key($item) === 'friend_request' && $item->actor !== null)
<span class="actions cm-acts"><form method="post" action="{{ url('/friends/'.$item->actor->username.'/accept') }}">@csrf<input type="hidden" name="back" value="inbox"><x-button>{{ __('community.friends.accept_short') }}</x-button></form><form method="post" action="{{ url('/friends/'.$item->actor->username.'/decline') }}">@csrf<input type="hidden" name="back" value="inbox"><x-button>{{ __('community.friends.decline') }}</x-button></form></span>
@elseif (InboxLine::key($item) === 'group_invite')
<span class="actions cm-acts"><a href="{{ url('/groups/invites') }}">[&nbsp;{{ __('community.groups.open_invites') }}&nbsp;]</a></span>
@elseif (InboxLine::key($item) === 'group_added')
<span class="actions cm-acts"><a href="{{ url('/groups') }}">[&nbsp;{{ __('community.groups.open') }}&nbsp;]</a></span>
@elseif ($itemCrew !== null && InboxLine::key($item) === 'crew_request' && $item->actor !== null)
<span class="actions cm-acts"><form method="post" action="{{ url('/crew/'.$itemCrew.'/requests/'.$item->actor->username.'/accept') }}" data-crew-accept="{{ $item->actor->username }}">@csrf<x-button>{{ __('community.crews.accept') }}</x-button></form><form method="post" action="{{ url('/crew/'.$itemCrew.'/requests/'.$item->actor->username.'/decline') }}">@csrf<x-button>{{ __('community.crews.decline') }}</x-button></form></span>
@endif
</li>
@endforeach
</ol>
@endif
<p class="cm-foot">@if ($next !== null)<a href="{{ $next }}" rel="next">[&nbsp;{{ __('common.lists.next') }}&nbsp;]</a> @endif<a href="{{ route('account.notifications') }}">[&nbsp;{{ __('community.inbox.settings') }}&nbsp;]</a></p>
</div>
@endsection
