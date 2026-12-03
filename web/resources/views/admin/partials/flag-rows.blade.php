@if ($flags !== [])
<x-table :rows="count($flags)" :caption="__('admin.pastes.flags')" class="stack">
<thead>
<tr>
<th scope="col" class="shrink">{{ __('admin.flags.columns.flag') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.severity') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.type') }}</th>
<th scope="col">{{ __('admin.flags.columns.summary') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.revisions') }}</th>
<th scope="col" class="shrink">{{ __('admin.flags.columns.status') }}</th>
</tr>
</thead>
<tbody>
@foreach ($flags as $flag)
<tr>
<td class="nowrap" data-label="{{ __('admin.flags.columns.flag') }}"><span class="v"><a href="{{ route('admin.flags.show', ['uuid' => $flag->id]) }}"><code title="{{ $flag->id }}">{{ substr($flag->id, -8) }}</code></a></span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.severity') }}"><span class="v">@include('admin.partials.severity', ['severity' => $flag->severity])</span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.type') }}"><span class="v">{{ __('admin.flags.types.'.$flag->flagType) }}</span></td>
<td data-label="{{ __('admin.flags.columns.summary') }}"><span class="v"><span class="clip" title="{{ $flag->summary }}"><bdi>{{ $flag->summary }}</bdi></span></span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.revisions') }}"><span class="v">@include('admin.partials.flag-revisions', ['flag' => $flag])</span></td>
<td class="nowrap" data-label="{{ __('admin.flags.columns.status') }}"><span class="v"><span @class(['tag-danger' => $flag->status === 'open'])>{{ __('admin.flags.statuses.'.$flag->status) }}</span></span></td>
</tr>
@endforeach
</tbody>
</x-table>
@else
<p class="empty-box">{{ __('admin.flags.none') }}</p>
@endif
