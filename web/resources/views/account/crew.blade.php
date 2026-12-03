@use('App\View\Components\Name')
@use('App\View\Crews')
@use('App\View\Format')
@use('App\View\NameRef')
@use('App\View\Rows')
@extends('layouts.site')
@php
    $crewView = Crews::from($crew ?? null);
    $crewInvites = [];
    foreach (Rows::items($invites ?? []) as $crewInvite) {
        $crewTag = data_get($crewInvite, 'tag');
        if (is_string($crewTag) && preg_match(NameRef::CREW_TAG, $crewTag) === 1) {
            $crewInviteName = data_get($crewInvite, 'name');
            $crewInvites[] = ['tag' => $crewTag, 'name' => is_string($crewInviteName) ? Format::cleanTitle($crewInviteName) : '', 'by' => NameRef::from(data_get($crewInvite, 'by'))];
        }
    }
    $crewAsked = data_get($request ?? null, 'tag');
    $crewAsked = is_string($crewAsked) && preg_match(NameRef::CREW_TAG, $crewAsked) === 1 ? $crewAsked : null;
    $crewInvitable = ($invitesEnabled ?? true) !== false;
    $crewRole = Crews::role($viewer ?? null) ?? Crews::role($crew ?? null);
@endphp

@section('title', __('community.crews.your_crew'))
@section('robots', 'noindex, nofollow')

@section('content')
<div class="panel">
@include('account.partials.head', ['section' => 'crew'])
<h3>{{ __('community.crews.your_crew') }}</h3>
@if ($crewView !== null)
<p class="acct-line"><span>@if ($crewView->name() !== null)<bdi dir="auto">{{ $crewView->name() }}</bdi> @endif<span class="crew-tag" dir="ltr">{{ $crewView->label() }}</span></span> <a href="{{ $crewView->url() }}">[&nbsp;{{ __('community.crews.open') }}&nbsp;]</a></p>
@if ($crewRole === 'owner')
<p class="meta">{{ __('community.crews.owner_leave') }} <a class="nowrap" href="{{ $crewView->url('/settings') }}#ownership">[&nbsp;{{ __('community.crews.transfer') }}&nbsp;]</a></p>
@elseif ($crewRole !== null)
<form method="post" action="{{ $crewView->url('/leave') }}" class="inline-act">@csrf<input type="hidden" name="confirm" value="1"><button type="submit" class="linkish danger" data-confirm="{{ __('community.crews.leave_confirm', ['tag' => $crewView->label()]) }}">[&nbsp;{{ __('community.crews.leave') }}&nbsp;]</button></form>
@endif
@else
<p class="acct-line"><span class="meta">{{ __('community.crews.none') }}</span> <a href="{{ url('/crews/new') }}">[&nbsp;{{ __('community.crews.start') }}&nbsp;]</a></p>
@endif
@if ($crewAsked !== null)
<p class="meta">{{ __('community.crews.your_request', ['tag' => '<'.mb_strtoupper($crewAsked).'>']) }}</p>
@endif
@if ($crewInvites !== [])
<h3>{{ __('community.crews.your_invites') }}</h3>
<ul class="acct-rows">
@foreach ($crewInvites as $crewInvite)
<li class="acct-line"><span><a class="crew-tag" href="{{ url('/crew/'.$crewInvite['tag']) }}" dir="ltr">&lt;{{ mb_strtoupper($crewInvite['tag']) }}&gt;</a>@if ($crewInvite['name'] !== '') <bdi dir="auto">{{ $crewInvite['name'] }}</bdi>@endif @if ($crewInvite['by'] !== null)<span class="meta">· {{ Format::rich('community.crews.invited_by', ['name' => Name::html($crewInvite['by'], 'meta', true)]) }}</span>@endif</span>
<span class="actions"><form method="post" action="{{ url('/crew/'.$crewInvite['tag'].'/join') }}" class="inline-act">@csrf<button type="submit" class="linkish">[&nbsp;{{ __('public.crew.join') }}&nbsp;]</button></form><form method="post" action="{{ url('/crew/'.$crewInvite['tag'].'/invites/decline') }}" class="inline-act">@csrf<button type="submit" class="linkish">[&nbsp;{{ __('community.crews.decline') }}&nbsp;]</button></form></span></li>
@endforeach
</ul>
@endif
<form method="post" action="{{ url('/account/crew') }}" class="pform">
@csrf
<input type="hidden" name="invites" value="0">
<label class="check"><input type="checkbox" name="invites" value="1" @checked($crewInvitable)>{{ __('community.crews.invites_setting') }}</label>
<div class="acts"><x-button :primary="true">{{ __('account.profile.save') }}</x-button></div>
</form>
</div>
@endsection
