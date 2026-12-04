# Hash the build job and its workflow-level settings. Preserve scalar spelling:
# YAML 1.1 readers can otherwise collapse distinct GitHub values such as on and yes.
require "digest"
require "psych"

reference, job_id = ARGV
path = reference.to_s[%r{\A[^/]+/[^/]+/(\.github/workflows/[^/]+\.ya?ml)@.+\z}, 1] ||
       reference.to_s[%r{\A\.github/workflows/[^/]+\.ya?ml\z}]
abort "Invalid workflow reference" unless path && job_id && !job_id.empty?

source = File.read(path)
tree = Psych.parse_stream(source)
fields = tree.children.fetch(0).root.children.each_slice(2).to_a
recipe = source
if fields.all? { |key, _| key.scalar? }
  jobs = fields.find { |key, _| key.value == "jobs" }&.last
  if jobs&.mapping?
    pairs = jobs.children.each_slice(2).to_a
    if pairs.all? { |key, _| key.scalar? && key.value != "<<" }
      selected = pairs.find { |key, _| key.value == job_id } or abort "Missing workflow job"
      jobs.children.replace(selected)
      # An alias may refer to a definition in an omitted job.
      recipe = tree.yaml unless tree.any?(&:alias?)
    end
  end
end
print Digest::SHA256.hexdigest(recipe)
