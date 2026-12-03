@use('App\View\Format')
@extends('layouts.site')

@section('title', __('admin.users.title').' - '.__('admin.title'))
@section('robots', 'noindex, nofollow')

@push('scripts')
@vite('resources/ts/entries/admin.ts')
@endpush

@section('content')
<div class="panel">
@include('admin.partials.head', ['section' => 'users'])
<h3>@if ($query === null){{ __('admin.users.title') }}@else{{ __('admin.users.title') }} / <bdi>{{ __('admin.users.results', ['query' => $query]) }}</bdi>@endif</h3>
<form method="post" action="{{ route('admin.users.search') }}" class="pform" role="search">
@csrf
<div class="fields">
<label for="q">{{ __('admin.users.search_label') }}</label>
<div class="ctl">
<input type="search" id="q" name="q" required maxlength="24" pattern="[A-Za-z0-9_]{1,24}" value="{{ $query ?? '' }}" autocomplete="off" autocapitalize="off" spellcheck="false" dir="ltr" aria-describedby="q-hint">
<span class="hint" id="q-hint">{{ $query === null ? __('admin.users.search_hint') : __('admin.users.results_hint') }}</span>
</div>
<div class="after acts"><x-button>{{ __('admin.users.search') }}</x-button>@if ($query !== null)<a href="{{ route('admin.users') }}">[&nbsp;{{ __('admin.users.all') }}&nbsp;]</a>@endif</div>
</div>
</form>
@if ($users !== [])
<x-table :rows="count($users)" :caption="__('admin.users.title')" class="stack">
<thead>
<tr>
<th scope="col">{{ __('admin.users.columns.username') }}</th>
<th scope="col" class="shrink">{{ __('admin.users.columns.role') }}</th>
<th scope="col" class="shrink">{{ __('admin.users.columns.state') }}</th>
<th scope="col" class="shrink">{{ __('admin.users.columns.created') }}</th>
<th scope="col" class="shrink">{{ __('admin.users.columns.last_login') }}</th>
</tr>
</thead>
<tbody>
@foreach ($users as $user)
<tr>
<td class="nowrap" data-label="{{ __('admin.users.columns.username') }}"><span class="v"><x-name :name="$user->username" :rank="$ranks[$user->id] ?? null" context="admin" /></span></td>
<td class="nowrap" data-label="{{ __('admin.users.columns.role') }}"><span class="v"><span @class(['role', 'role-staff' => $user->isStaff()])>{{ __('account.profile.roles.'.$user->role) }}</span></span></td>
<td class="nowrap" data-label="{{ __('admin.users.columns.state') }}"><span class="v"><span @class(['tag-danger' => $user->isBanned()])>{{ $user->isBanned() ? __('admin.users.banned_state') : __('admin.users.active') }}</span></span></td>
<td class="nowrap" data-label="{{ __('admin.users.columns.created') }}"><span class="v"><time datetime="{{ Format::iso($user->created_at) }}">{{ Format::time($user->created_at) }}</time></span></td>
<td class="nowrap" data-label="{{ __('admin.users.columns.last_login') }}"><span class="v">@if ($user->last_login_at !== null)<time datetime="{{ Format::iso($user->last_login_at) }}">{{ Format::time($user->last_login_at) }}</time>@else<span class="meta">{{ __('admin.common.never') }}</span>@endif</span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ $query === null ? __('admin.users.none') : __('admin.users.no_match') }}</p>
@endif
<x-pager :next="$next" />
</div>
@endsection
