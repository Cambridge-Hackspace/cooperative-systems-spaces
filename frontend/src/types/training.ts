import type { User } from './index'
// Training system types for the frontend

export enum TrainingStatus {
  NotStarted = 'not_started',
  InProgress = 'in_progress',
  Completed = 'completed',
  Failed = 'failed',
  Expired = 'expired',
}

export enum AssessmentType {
  Practical = 'practical',
  Written = 'written',
  Both = 'both',
  ObservationOnly = 'observation_only',
}

/** A tool's course, or the space's own (onboarding). */
export type TrainingCourse = 'tool' | 'space'

/** How a step is completed: the ways that exist, or by signing documents. */
export type TrainingStepKind = 'standard' | 'signature'
/** How a signing step may be signed. */
export type SignatureMethods = 'typed' | 'drawn' | 'either'

export interface TrainingStep {
  id: string
  // null for a step in the space's own course (onboarding), which has no tool.
  tool_id: string | null
  course: TrainingCourse
  // 'signature': completed only by signing its documents, on the page.
  kind: TrainingStepKind
  signature_methods: SignatureMethods
  step_number: number
  step_name: string // Changed from 'title' to match backend
  description: string
  // The safety documentation for this step: a path on this site such as
  // `/wiki/safety/lathe`, or an external link. The server has always sent this
  // -- it is on `TrainingStep` in models/training.rs and in every step the
  // overview endpoint returns -- but this interface omitted it, so the frontend
  // discarded it and no UI ever showed a member the document.
  training_materials_url?: string
  assessment_type: AssessmentType
  // Server-sent, and not settable from either step form -- neither sends it,
  // so a step created through this UI always has the column default. Read here
  // only so the editor can grey out self-service on a step that does require an
  // assessment, which the server refuses anyway.
  requires_assessment?: boolean
  passing_score?: number
  expires_after_days?: number
  is_active: boolean
  // Whether the trainee may confirm this step themselves. False for every step
  // unless staff turn it on, and never true on a step requiring an assessment
  // -- the server refuses that pairing at create and update.
  self_attestable?: boolean
  created_at: string
  updated_at: string
}

export interface CreateTrainingStepRequest {
  // Omitted for the space's course.
  tool_id?: string
  course?: TrainingCourse
  kind?: TrainingStepKind
  signature_methods?: SignatureMethods
  step_number: number
  step_name: string // Changed from 'title' to match backend
  description: string
  training_materials_url?: string
  assessment_type: AssessmentType
  passing_score?: number
  expires_after_days?: number
  is_active?: boolean
  self_attestable?: boolean
}

export interface UpdateTrainingStepRequest {
  step_number?: number
  step_name?: string // Changed from 'title' to match backend
  description?: string
  training_materials_url?: string
  assessment_type?: AssessmentType
  passing_score?: number
  expires_after_days?: number
  is_active?: boolean
  self_attestable?: boolean
}

export interface TrainingPrerequisite {
  id: string
  training_step_id: string
  prerequisite_step_id: string
  created_at: string
}

export interface CreateTrainingPrerequisiteRequest {
  training_step_id: string
  prerequisite_step_id: string
}

export interface UserTrainingProgress {
  id: string
  user_id: string
  training_step_id: string
  status: TrainingStatus
  instructor_id?: string
  started_at?: string
  completed_at?: string
  expires_at?: string
  assessment_score?: number
  notes?: string
  // The documentation URL as it stood when this step was completed. The step's
  // own `training_materials_url` is mutable, so reading the current one would
  // report what the document says now, not what was agreed to.
  acknowledged_materials_url?: string
  created_at: string
  updated_at: string
  // Additional fields for compatibility
  user?: User // populated when the server joins the user row
  instructor?: User // populated when the server joins the instructor row
}

export interface StartTrainingRequest {
  training_step_id: string
  instructor_id?: string
  notes?: string
}

export interface CompleteTrainingRequest {
  training_step_id: string
  passed: boolean
  assessment_score?: number
  notes?: string
}

export interface TrainingInstructor {
  id: string
  user_id: string
  training_step_id: string
  certified_by: string
  certified_at: string
  expires_at?: string
  created_at: string
  updated_at: string
}

export interface CertifyInstructorRequest {
  user_id: string
  training_step_id: string
  expires_at?: string
}

export interface TrainingStepWithProgress {
  step: TrainingStep
  user_progress?: UserTrainingProgress
  prerequisites: TrainingStep[]
  is_available?: boolean
  instructor_required?: boolean
  // No aliases here, deliberately. `progress` and `can_start` used to sit in
  // this interface labeled "Alias for user_progress" and "Alias for
  // is_available" -- and nothing populated an alias. The server serializes its
  // own field names (models/training.rs:280), so both arrived `undefined` on
  // every response, and ToolTrainingModal read them: Start, Mark Complete and
  // Retry Training keyed off fields that were never set, so none of the three
  // rendered for anyone, on any step. An alias that nothing assigns is a
  // second name for `undefined`.
  //
  // `has_users_with_progress` was the same thing without a reader.
}

export interface ToolTrainingOverview {
  tool_id: string
  tool_name: string
  steps: TrainingStepWithProgress[]
  overall_progress: number
  can_access_tool: boolean
  next_step?: TrainingStep
}

export interface TrainingQuery {
  tool_id?: string
  course?: TrainingCourse
  user_id?: string
  instructor_id?: string
  status?: TrainingStatus
  page?: number
  per_page?: number
}

// Extended tool interface with training information
export interface ToolWithTraining {
  id: string
  name: string
  description?: string
  category: string
  status: string
  requires_training: boolean
  training_overview?: ToolTrainingOverview
  can_access: boolean
  training_steps_count: number
  completed_steps_count: number
  created_at: string
  updated_at: string
}

/**
 * Where a member stands on the space's course. `no_course` means the space has
 * none yet -- not that there is nothing to do.
 */
export type OnboardingState = 'no_course' | 'incomplete' | 'complete'

export interface SpaceCourseOverview {
  state: OnboardingState
  steps: TrainingStepWithProgress[]
}

/** A signature without the drawing, which is fetched on its own. */
export interface SignatureSummary {
  id: string
  document_id: string
  version_id: string
  version: number
  title: string
  sha256: string
  method: 'typed' | 'drawn'
  typed_name: string | null
  signed_at: string
}

/** One document on a signing step, as the member is asked to sign it. */
export interface StepDocumentView {
  document_id: string
  version_id: string
  version: number
  title: string
  html: string
  sha256: string
  signed: SignatureSummary | null
}

export interface SigningStepView {
  step_id: string
  step_name: string
  signature_methods: SignatureMethods
  documents: StepDocumentView[]
  complete: boolean
}

/** What a member signed, exactly as it was, and how. */
export interface SignedCopy {
  signature: SignatureSummary
  user_id: string
  html: string
  has_drawing: boolean
  current: boolean
}

export interface SignRequest {
  version_id: string
  sha256: string
  method: 'typed' | 'drawn'
  typed_name?: string
  drawing?: string
}
