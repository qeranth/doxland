@use('App\View\Format')
@use('App\View\When')
@use('App\View\Panel\Badges')
@extends('layouts.site')

@section('title', $subject->username.' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'users'])
@php
    $banned = $subject->isBanned();
    $loginRows = [];
    foreach ($logins as $outcome => $count) {
        $loginRows[] = ['label' => __('admin.users.outcomes.'.$outcome), 'value' => $count, 'alert' => $outcome !== 'success' && $outcome !== 'totp_success'];
    }
@endphp
<h3><bdi>{{ $subject->username }}</bdi><x-rank-badge :rank="$subjectRank ?? null" /></h3>
<p class="adm-summary"><span @class(['role', 'role-staff' => $subject->isStaff()])>{{ __('account.profile.roles.'.$subject->role) }}</span> · {{ __('account.overview.joined', ['date' => When::date($subject->created_at)]) }} · <span @class(['tag-danger' => $banned])>{{ $banned ? __('admin.users.banned_state') : __('admin.users.active') }}</span>@if (is_array($social ?? null)) · {{ __('admin.users.social', ['followers' => Format::number($social['followers']), 'following' => Format::number($social['following'])]) }}@endif <a href="{{ route('user.show', ['username' => $subject->username]) }}">[&nbsp;{{ __('admin.users.public_profile') }}&nbsp;]</a></p>
@if ($self)
<p class="meta">{{ __('admin.users.yourself') }}</p>
@endif
<h3>{{ __('admin.users.actions') }}</h3>

@if (($isAdmin ?? false) === true)
@unless ($self)
<fieldset @class(['zone', 'zone-danger' => ! $banned]) id="ban">
<legend><h3>{{ $banned ? __('admin.users.unban') : __('admin.users.ban') }}</h3></legend>
<p class="hint">{{ $banned ? __('admin.users.unban_hint') : __('admin.users.ban_hint') }}</p>
<form method="post" action="{{ route($banned ? 'admin.users.unban' : 'admin.users.ban', ['username' => $subject->username]) }}" class="pform">
@csrf
<div class="fields">
@include('admin.partials.reason', ['prefix' => 'ban'])
<div class="after acts"><x-button :danger="! $banned" data-confirm="{{ $banned ? __('admin.users.unban_confirm', ['username' => $subject->username]) : __('admin.users.ban_confirm', ['username' => $subject->username]) }}">{{ $banned ? __('admin.users.unban') : __('admin.users.ban') }}</x-button></div>
</div>
</form>
</fieldset>
<fieldset class="zone zone-danger">
<legend><h3>{{ __('admin.users.change_role') }}</h3></legend>
<p class="hint">{{ __('admin.users.role_hint') }}</p>
<form method="post" action="{{ route('admin.users.role', ['username' => $subject->username]) }}" class="pform">
@csrf
<div class="fields">
<label for="role">{{ __('admin.users.role') }}</label>
<div class="ctl">
<span class="select"><select id="role" name="role">
@foreach ($roles as $role)
<option value="{{ $role }}" @selected($subject->role === $role)>{{ __('account.profile.roles.'.$role) }}</option>
@endforeach
</select></span>
</div>
<div class="after"><label class="check"><input type="checkbox" name="confirm" value="1" required>{{ __('admin.common.confirm') }}</label></div>
<div class="after acts"><x-button danger data-confirm="{{ __('admin.users.role_confirm', ['username' => $subject->username]) }}">{{ __('admin.users.change_role') }}</x-button></div>
</div>
</form>
</fieldset>
<p class="hint">{{ __('admin.common.reauth_hint') }}</p>
@endunless
@endif
@include('admin.users.partials.forms', ['payAccount' => $payAccount ?? null, 'telegramLink' => $telegramLink ?? null, 'channelRestriction' => $channelRestriction ?? null])
@if (($isAdmin ?? false) === true && ! $self && is_array($badges ?? null) && $badges !== [])
<details class="more adm-badges">
<summary>[&nbsp;{{ __('admin.users.badge_revoke') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<p class="hint">{{ __('admin.users.badge_revoke_hint') }}</p>
@foreach ($badges as $badge)
@if (Badges::known($badge->badge) !== null)
<form method="post" action="{{ url('/admin/users/'.rawurlencode($subject->username).'/badges/'.$badge->badge.'/revoke') }}" class="pform">
@csrf
<div class="fields">
<span class="label">{{ __('admin.users.badge') }}</span>
<div class="ctl"><x-badge :code="$badge->badge" :times="$badge->times" /></div>
@include('admin.partials.reason', ['prefix' => 'badge-'.str_replace('_', '-', $badge->badge)])
<div class="after acts"><x-button danger data-confirm="{{ __('admin.users.badge_confirm', ['username' => $subject->username]) }}">{{ __('admin.users.badge_revoke') }}</x-button></div>
</div>
</form>
@endif
@endforeach
</div>
</details>
@endif
<details class="more adm-props">
<summary>[&nbsp;{{ __('admin.users.properties') }}&nbsp;<span class="caret" aria-hidden="true">v</span>&nbsp;]</summary>
<div class="more-body">
<x-table :caption="__('admin.users.profile')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.users.fields.username') }}</th><td>{{ $subject->username }}</td></tr>
<tr><th scope="row">{{ __('admin.users.fields.id') }}</th><td><code dir="ltr">{{ $subject->id }}</code></td></tr>
<tr><th scope="row">{{ __('admin.users.fields.role') }}</th><td><span @class(['role', 'role-staff' => $subject->isStaff()])>{{ __('account.profile.roles.'.$subject->role) }}</span></td></tr>
<tr><th scope="row">{{ __('admin.users.fields.created') }}</th><td><time datetime="{{ Format::iso($subject->created_at) }}">{{ Format::timeUtc($subject->created_at) }}</time></td></tr>
<tr><th scope="row">{{ __('admin.users.fields.last_login') }}</th><td>@if ($subject->last_login_at !== null)<time datetime="{{ Format::iso($subject->last_login_at) }}">{{ Format::timeUtc($subject->last_login_at) }}</time>@else<span class="meta">{{ __('admin.common.never') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.users.fields.password_changed') }}</th><td><time datetime="{{ Format::iso($subject->password_changed_at) }}">{{ Format::timeUtc($subject->password_changed_at) }}</time></td></tr>
<tr><th scope="row">{{ __('admin.users.fields.two_factor') }}</th><td>@include('account.partials.two-factor-state', ['state' => $twoFactor])</td></tr>
<tr><th scope="row">{{ __('admin.users.fields.sessions') }}</th><td>{{ Format::number($sessionCount) }}</td></tr>
<tr><th scope="row">{{ __('admin.users.fields.ban') }}</th><td><span @class(['tag-danger' => $banned])>{{ $banned ? __('admin.users.banned_state') : __('admin.users.active') }}</span></td></tr>
@if ($subject->banned_at !== null)
<tr><th scope="row">{{ __('admin.users.fields.banned_at') }}</th><td><time datetime="{{ Format::iso($subject->banned_at) }}">{{ Format::timeUtc($subject->banned_at) }}</time></td></tr>
<tr><th scope="row">{{ __('admin.users.fields.banned_by') }}</th><td>@if ($bannedBy !== null)<x-name :name="$bannedBy" context="admin" />@else<span class="meta">{{ __('admin.common.unknown') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.users.fields.ban_reason') }}</th><td>@if (($subject->ban_reason ?? '') === '')<span class="meta">-</span>@else<bdi>{{ $subject->ban_reason }}</bdi>@endif</td></tr>
@endif
</tbody>
</x-table>
@if (($isAdmin ?? false) === true)
@include('admin.users.partials.rank', ['payAccount' => $payAccount ?? null])
@endif
@include('admin.users.partials.telegram', ['telegramLink' => $telegramLink ?? null])
@include('admin.users.partials.channel', ['channelRestriction' => $channelRestriction ?? null])
<h4>{{ __('admin.users.logins') }}</h4>
@if ($loginRows === [])
<p class="empty-box">{{ __('admin.users.no_logins') }}</p>
@else
@include('admin.partials.bars', ['caption' => __('admin.users.logins'), 'rows' => $loginRows, 'width' => 24])
@endif

</div>
</details>
<h3>{{ __('admin.users.reports_against') }}</h3>
@if (is_array($reportsAgainst ?? null) && $reportsAgainst !== [])
@include('admin.partials.report-rows', ['reports' => $reportsAgainst])
@else
<p class="meta">{{ __('admin.users.no_reports_against') }}</p>
@endif
<h3>{{ __('admin.users.recent_pastes') }}</h3>
@if ($pastes !== [])
<x-table :rows="count($pastes)" :caption="__('admin.users.recent_pastes')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.id') }}</th>
<th scope="col">{{ __('admin.pastes.columns.title') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.visibility') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.status') }}</th>
<th scope="col" class="shrink">{{ __('admin.pastes.columns.created') }}</th>
</tr>
</thead>
<tbody>
@foreach ($pastes as $paste)
<tr>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.id') }}"><span class="v"><a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}"><code>{{ $paste->id }}</code></a></span></td>
<td data-label="{{ __('admin.pastes.columns.title') }}"><span class="v"><span class="clip" title="{{ Format::title($paste) }}"><bdi>{{ Format::title($paste) }}</bdi></span>@include('admin.partials.paste-props', ['paste' => $paste, 'short' => true])</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.visibility') }}"><span class="v">{{ __('public.visibility.'.$paste->visibility) }}</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.status') }}"><span class="v">@include('admin.partials.paste-status', ['status' => $paste->status])</span></td>
<td class="nowrap" data-label="{{ __('admin.pastes.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($paste->createdAt) }}">{{ Format::time($paste->createdAt) }}</time></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.pastes.none') }}</p>
@endif

@include('admin.partials.notes', ['notes' => $notes, 'noteTarget' => route('admin.users.notes', ['username' => $subject->username])])
</div>
@endsection
