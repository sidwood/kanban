// Reads are ordered within one authority state. Use separate states when a
// collection and its selected object have independent lifetimes.
export interface IScopeState {
  scopeKey: string | null
  scopeGeneration: number
  readSequence: number
}

export interface IScopeClaim {
  readonly key: string | null
  readonly generation: number
  readonly read: number | null
}

export function emptyScope(): IScopeState {
  return { scopeKey: null, scopeGeneration: 0, readSequence: 0 }
}

export function projectScopeKey(projectId: number | null): string {
  return projectId === null ? 'project:none' : `project:${projectId}`
}

export function adoptScope(state: IScopeState, key: string): IScopeClaim {
  if (state.scopeKey !== key) {
    state.scopeGeneration += 1
    state.scopeKey = key
    state.readSequence = 0
  }
  state.readSequence += 1
  return { key, generation: state.scopeGeneration, read: state.readSequence }
}

export function issueRead(state: IScopeState): IScopeClaim {
  state.readSequence += 1
  return { key: state.scopeKey, generation: state.scopeGeneration, read: state.readSequence }
}

// Commands survive unrelated reads, but never a scope change.
export function issueCommand(state: IScopeState): IScopeClaim {
  return { key: state.scopeKey, generation: state.scopeGeneration, read: null }
}

export function scopeHolds(state: IScopeState, claim: IScopeClaim): boolean {
  if (claim.key !== state.scopeKey || claim.generation !== state.scopeGeneration) return false
  return claim.read === null || claim.read === state.readSequence
}

export function scopeIs(state: IScopeState, key: string): boolean {
  return state.scopeKey === key
}

export function releaseScope(state: IScopeState): void {
  state.scopeGeneration += 1
  state.scopeKey = null
  state.readSequence = 0
}
