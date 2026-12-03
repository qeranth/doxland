@use('App\View\Crews')
@use('App\View\NameRef')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
    $crewRole = Crews::role($viewer ?? null);
    $crewManager = in_array($crewRole, ['owner', 'admin'], true);
    $crewRows = static function (mixed $rows): array {
        $out = [];
        foreach (Rows::items($rows) as $row) {
            $ref = NameRef::from(data_get($row, 'user') ?? $row);
            if ($ref !== null) {
                $role = data_get($row, 'role');
                $out[] = ['ref' => $ref, 'role' => is_string($role) && in_array($role, Crews::ROLES, true) ? $role : 'member'];
            }
        }

        return $out;
    };
    $crewMembers = $crewRows($members ?? []);
    $crewInvites = $crewManager ? $crewRows($invites ?? []) : [];
    $crewRequests = $crewManager ? $crewRows($requests ?? []) : [];
@endphp

@section('title', $crewView?->label() ?? __('public.crew.gone'))
@section('robots', 'noindex, nofollow')

@section('modules', 'crew')

@section('content')
@include('account.partials.keyring-island')
@include('account.partials.keyring-prompt')
@if ($crewView === null)
<x-empty :text="__('public.crew.gone')" />
@else
@include('crew.partials.head', ['crewTab' => 'members'])
<ol class="plist crew-members" aria-label="{{ __('public.crew.tabs.members') }}">
@foreach ($crewMembers as $crewMember)
@php($crewOther = $crewMember['ref']->username !== auth()->user()?->username)
<li{{ NameRef::rowClass($crewMember['ref']) }}>
<p class="crew-member"><x-name :user="$crewMember['ref']" context="list" /> <span class="tag">{{ __('public.crew.roles.'.$crewMember['role']) }}</span></p>
@if ($crewOther && ($crewRole === 'owner' || ($crewRole === 'admin' && $crewMember['role'] === 'member')))
<x-menu :label="__('common.menu.more')" :hint="__('public.profile.more_hint', ['name' => $crewMember['ref']->username])">
@if ($crewRole === 'owner' && $crewMember['role'] !== 'owner')
<li><form method="post" action="{{ $crewView->url('/members/'.$crewMember['ref']->username.'/role') }}">@csrf<input type="hidden" name="role" value="{{ $crewMember['role'] === 'admin' ? 'member' : 'admin' }}"><input type="hidden" name="confirm" value="1"><button type="submit" class="linkish">{{ $crewMember['role'] === 'admin' ? __('community.crews.make_member') : __('community.crews.make_admin') }}</button></form></li>
<li><form method="post" action="{{ $crewView->url('/transfer') }}">@csrf<input type="hidden" name="username" value="{{ $crewMember['ref']->username }}"><input type="hidden" name="confirm" value="1"><button type="submit" class="linkish" data-confirm="{{ __('community.crews.transfer_confirm', ['name' => $crewMember['ref']->username, 'tag' => $crewView->label()]) }}">{{ __('community.crews.transfer') }}</button></form></li>
@endif
<li class="sep" role="separator"></li>
<li><form method="post" action="{{ $crewView->url('/members/'.$crewMember['ref']->username.'/remove') }}">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('community.crews.remove_confirm', ['name' => $crewMember['ref']->username, 'tag' => $crewView->label()]) }}">{{ __('community.crews.remove') }}</button></form></li>
</x-menu>
@endif
</li>
@endforeach
</ol>
@if ($crewManager)
@if ($crewView->members >= 100)
<h3>{{ __('community.crews.invite') }}</h3>
<p class="meta">{{ __('community.crews.full') }}</p>
@else
<h3>{{ __('community.crews.invite_friends') }}</h3>
<div class="js-only" data-crew-friends>
@include('community.groups.partials.picker', ['pickerFriends' => $friends ?? [], 'pickerMode' => 'crew-invite-friend', 'pickerLabels' => [__('community.crews.invite'), __('community.crews.invited_state')], 'pickerEmpty' => __('community.crews.no_friends')])
</div>
<h3>{{ __('community.crews.invite') }}</h3>
<form method="post" action="{{ $crewView->url('/invite') }}" class="form narrow" data-crew-invite>
@csrf
@if ($errors->has('username'))
<x-notice type="error">{{ __('community.crews.cannot_invite') }}</x-notice>
@endif
<div class="field">
<label for="crew-invite">{{ __('community.messages.username') }}</label>
<span class="inline-ctl"><input type="text" id="crew-invite" name="username" required minlength="3" maxlength="24" pattern="[a-z0-9_]{3,24}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr"><x-button>{{ __('community.crews.invite') }}</x-button></span>
</div>
</form>
@endif
<h3>{{ __('community.crews.invites') }}</h3>
@if ($crewInvites === [])
<p class="meta">{{ __('public.crew.empty_members') }}</p>
@else
<ul class="acct-rows">
@foreach ($crewInvites as $crewInvite)
<li class="acct-line"><span><x-name :user="$crewInvite['ref']" context="list" /></span>
<form method="post" action="{{ $crewView->url('/invites/'.$crewInvite['ref']->username.'/cancel') }}" class="inline-act">@csrf<button type="submit" class="linkish">[&nbsp;{{ __('community.crews.cancel') }}&nbsp;]</button></form></li>
@endforeach
</ul>
@endif
@if ($crewRequests !== [])
<h3>{{ __('community.crews.requests') }}</h3>
<ul class="acct-rows">
@foreach ($crewRequests as $crewRequest)
<li class="acct-line"><span><x-name :user="$crewRequest['ref']" context="list" /></span>
<span class="actions"><form method="post" action="{{ $crewView->url('/requests/'.$crewRequest['ref']->username.'/accept') }}" class="inline-act" data-crew-accept="{{ $crewRequest['ref']->username }}">@csrf<button type="submit" class="linkish">[&nbsp;{{ __('community.crews.accept') }}&nbsp;]</button></form><form method="post" action="{{ $crewView->url('/requests/'.$crewRequest['ref']->username.'/decline') }}" class="inline-act">@csrf<button type="submit" class="linkish">[&nbsp;{{ __('community.crews.decline') }}&nbsp;]</button></form></span></li>
@endforeach
</ul>
@endif
@endif
@endif
@endsection
