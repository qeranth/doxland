@use('App\View\Format')
@if ($paste === null)
<p class="meta">{{ __('admin.common.paste_gone') }}</p>
@else
<x-table :caption="__('admin.pastes.meta')" class="kv">
<tbody>
<tr><th scope="row">{{ __('admin.pastes.columns.title') }}</th><td><a href="{{ route('admin.pastes.show', ['id' => $paste->id]) }}"><bdi>{{ Format::title($paste) }}</bdi></a> <code class="meta">{{ $paste->id }}</code></td></tr>
<tr><th scope="row">{{ __('admin.pastes.columns.author') }}</th><td>@if ($paste->ownerName !== null)<x-name :user="$paste->ownerRef ?? null" :name="$paste->ownerName" :rank="$paste->ownerRank" context="admin" />@else<span class="meta">{{ __('admin.common.anonymous') }}</span>@endif</td></tr>
<tr><th scope="row">{{ __('admin.pastes.columns.status') }}</th><td>@include('admin.partials.paste-status', ['status' => $paste->status]) <span class="meta">·</span> {{ __('public.visibility.'.$paste->visibility) }}</td></tr>
<tr><th scope="row">{{ __('admin.pastes.columns.size') }}</th><td><bdi>{{ Format::size($paste->sizeBytes) }}</bdi> <span class="meta">·</span> <bdi>{{ trans_choice('admin.pastes.line_count', $paste->lineCount, ['count' => Format::number($paste->lineCount)]) }}</bdi></td></tr>
<tr><th scope="row">{{ __('admin.pastes.columns.created') }}</th><td><time datetime="{{ Format::iso($paste->createdAt) }}">{{ Format::timeUtc($paste->createdAt) }}</time></td></tr>
</tbody>
</x-table>
@endif
