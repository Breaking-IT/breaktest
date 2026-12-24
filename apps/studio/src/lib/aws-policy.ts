// The IAM policy the AWS guide offers, for exactly the AWS calls of src-tauri/src/cloud.rs and
// cloud/marketplace.rs. tests/aws-policy.test.ts fails when Studio makes a call it does not allow.

type Statement = {
  Sid: string;
  Effect: "Allow";
  Action: string | string[];
  Resource: string | string[];
  Condition?: Record<string, Record<string, string | string[]>>;
};

/** The Name tag Studio gives its machines at launch; only those may be terminated. */
export const machineName = "BreakTest Studio";
export const machineTypes = ["c8g.medium", "t4g.medium"];

const statements: Statement[] = [
  {
    Sid: "CheckAccountAndSubscription",
    Effect: "Allow",
    Action: [
      "aws-marketplace:SearchAgreements", "aws-marketplace:ViewSubscriptions",
      "ec2:DescribeImages", "ec2:DescribeInstances", "ec2:DescribeSecurityGroups", "ec2:DescribeVpcs",
    ],
    Resource: "*",
  },
  {
    Sid: "LaunchStudioMachines",
    Effect: "Allow",
    Action: "ec2:RunInstances",
    Resource: "arn:aws:ec2:*:*:instance/*",
    Condition: { StringEquals: { "ec2:InstanceType": machineTypes, "aws:RequestTag/Name": machineName } },
  },
  {
    Sid: "UseImageNetworkAndDisk",
    Effect: "Allow",
    Action: "ec2:RunInstances",
    Resource: [
      "arn:aws:ec2:*::image/*", "arn:aws:ec2:*:*:network-interface/*", "arn:aws:ec2:*:*:security-group/*",
      "arn:aws:ec2:*:*:subnet/*", "arn:aws:ec2:*:*:volume/*",
    ],
  },
  {
    Sid: "NameMachinesAtLaunch",
    Effect: "Allow",
    Action: "ec2:CreateTags",
    Resource: "arn:aws:ec2:*:*:instance/*",
    Condition: { StringEquals: { "ec2:CreateAction": "RunInstances" } },
  },
  {
    Sid: "TerminateStudioMachines",
    Effect: "Allow",
    Action: "ec2:TerminateInstances",
    Resource: "arn:aws:ec2:*:*:instance/*",
    Condition: { StringEquals: { "aws:ResourceTag/Name": machineName } },
  },
];

/** Studio's groups have no tag, so this cannot be limited to them. */
const createGroups: Statement = {
  Sid: "CreateSecurityGroupForMyIp",
  Effect: "Allow",
  Action: ["ec2:AuthorizeSecurityGroupIngress", "ec2:CreateSecurityGroup", "ec2:DeleteSecurityGroup"],
  Resource: ["arn:aws:ec2:*:*:security-group/*", "arn:aws:ec2:*:*:security-group-rule/*", "arn:aws:ec2:*:*:vpc/*"],
};

export function awsPolicy(withGroups: boolean) {
  return { Version: "2012-10-17", Statement: withGroups ? [...statements, createGroups] : statements };
}

export const policyText = (withGroups: boolean) => JSON.stringify(awsPolicy(withGroups), null, 2);

/** A message to the AWS administrator, with the policy in it. */
export function adminRequest(withGroups: boolean): string {
  return `Hi,

I want to run load tests with BreakTest Studio on EC2 machines in our AWS account. Could you:

1. Give me access to the account with the policy below, preferably as an IAM Identity Center permission set.
2. Subscribe that same account to "BreakTest Load Generator" in AWS Marketplace. The software costs $1.99 per running machine per hour, on top of the AWS charges.
3. Check that the region we use is enabled and has a default VPC with a public subnet and an internet gateway.${withGroups ? "" : `
4. Create a security group in that default VPC with a single inbound rule: TCP 7357 from my public IPv4 address: [your IP address]/32.`}

Please send me:
- For IAM Identity Center: the start URL, the SSO region, the account ID and the role name.
- The AWS region to use${withGroups ? "" : " and the security group ID"}.

The policy allows launching only ${machineTypes.join(" and ")} machines named "${machineName}", and terminating only machines with that name.

${policyText(withGroups)}
`;
}
